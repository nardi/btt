//! Plans the legs of one open trip and streams the results as they finish.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use btt_model::{
    LegPlan, LegPlanningResult, NearbyDaySuggestion, PlanningRunId, PlanningSessionEvent, Trip,
    TripPlaceId,
};
use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;
use tokio_util::sync::CancellationToken;

use crate::backend::LegPlanningBackend;
use crate::input::{LegCacheKey, LegChainInput, leg_chain_inputs};
use crate::late_arrivals::{added_delay, delayed_chain};
use crate::pricing::{JourneyPricer, NoPrice};
use crate::runtime::{self, TaskHandle};

/// Time a session waits after the last trip change before it starts planning, so a burst of
/// edits leads to one run.
pub const DEFAULT_PLANNING_DEBOUNCE: Duration = Duration::from_millis(250);

/// Largest number of leg results the session keeps in memory before it clears them.
const MAXIMUM_CACHED_LEG_RESULTS: usize = 512;

/// Receives the events of a planning session, such as a Tauri channel to the frontend.
pub trait PlanningEventSink: Send + Sync + 'static {
    /// Delivers one event. Called while the session holds its lock, so events arrive in order.
    fn send_event(&self, event: PlanningSessionEvent);
}

/// Keeps leg results beyond a session, so reopening a trip or restarting the app needs no
/// replanning.
pub trait LegResultStore: Send + Sync + 'static {
    /// Returns the result stored under a key, if any. Failures count as a miss.
    fn load(&self, key: LegCacheKey) -> Option<LegPlanningResult>;

    /// Stores a result under a key and the backend namespace it belongs to. Failures are only
    /// logged, because the result is still delivered.
    fn store(&self, key: LegCacheKey, namespace: u64, result: &LegPlanningResult);
}

/// A result store that keeps nothing, for sessions that only cache in memory.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoLegResultStore;

impl LegResultStore for NoLegResultStore {
    fn load(&self, _: LegCacheKey) -> Option<LegPlanningResult> {
        None
    }

    fn store(&self, _: LegCacheKey, _: u64, _: &LegPlanningResult) {}
}

/// Plans the legs of one open trip.
///
/// Each trip change cancels the running plan, waits for the debounce time and then replans the
/// legs whose inputs differ from the ones the frontend has results for. Results stream to the
/// event sink leg by leg.
pub struct TripPlanningSession<
    S: PlanningEventSink,
    C: LegResultStore = NoLegResultStore,
    P: JourneyPricer = NoPrice,
> {
    /// State shared with the running planning task.
    shared: Arc<SessionShared<S, C, P>>,
}

/// Parts of a session that the planning task also uses.
struct SessionShared<S, C, P: JourneyPricer> {
    /// Plans single legs.
    backend: Arc<LegPlanningBackend<P>>,
    /// Receives the session's events.
    event_sink: S,
    /// Keeps leg results beyond the session, such as in the app database.
    result_store: C,
    /// Time to wait after a change before planning.
    debounce: Duration,
    /// Mutable state, locked only for short, non-blocking sections.
    state: Mutex<SessionState>,
}

/// A leg result in the memory of a session.
#[derive(Clone)]
struct CachedLeg {
    /// The result.
    result: LegPlanningResult,
    /// Whether the searches after the main plan have run for it. A result without journeys has
    /// no such searches, and a result from the result store always has them, because the
    /// session stores a result only once they have run.
    extras_planned: bool,
}

impl CachedLeg {
    /// Returns whether the leg still waits for its extra searches.
    fn extras_pending(&self) -> bool {
        !self.extras_planned && matches!(self.result, LegPlanningResult::Found(_))
    }
}

/// Mutable state of a session.
#[derive(Default)]
struct SessionState {
    /// Identifier for the next run.
    next_run_id: u32,
    /// Cache key of the result the frontend holds for each leg, keyed by arrival place.
    delivered_leg_keys: SmallVec<[(TripPlaceId, LegCacheKey); 16]>,
    /// Days that each chain added to the dates after it in the last run, keyed by its last
    /// arrival place. A run expects the same delay until it has the plan of the chain.
    added_delays: FxHashMap<TripPlaceId, u64>,
    /// Results of earlier runs, so undoing an edit needs no replanning.
    cached_results: FxHashMap<LegCacheKey, CachedLeg>,
    /// The run that is waiting or planning, if any.
    current_run: Option<CurrentRun>,
}

/// A run that has not finished yet.
struct CurrentRun {
    /// Fires when a newer change replaces this run.
    cancellation: CancellationToken,
    /// The task that waits for the debounce time and then plans.
    task: TaskHandle,
}

impl<S: PlanningEventSink, P: JourneyPricer> TripPlanningSession<S, NoLegResultStore, P> {
    /// Creates a session that plans with a backend and sends events to a sink, and keeps
    /// results in memory only.
    pub fn new(backend: Arc<LegPlanningBackend<P>>, event_sink: S, debounce: Duration) -> Self {
        Self::with_result_store(backend, event_sink, NoLegResultStore, debounce)
    }
}

impl<S: PlanningEventSink, C: LegResultStore, P: JourneyPricer> TripPlanningSession<S, C, P> {
    /// Creates a session that also looks up and keeps leg results in a store.
    pub fn with_result_store(
        backend: Arc<LegPlanningBackend<P>>,
        event_sink: S,
        result_store: C,
        debounce: Duration,
    ) -> Self {
        Self {
            shared: Arc::new(SessionShared {
                backend,
                event_sink,
                result_store,
                debounce,
                state: Mutex::new(SessionState::default()),
            }),
        }
    }

    /// Replaces the running plan with one for the changed trip. Natively this must be called from
    /// within a Tokio runtime.
    pub fn trip_changed(&self, trip: Trip) {
        let mut state = self.shared.lock_state();
        if let Some(previous_run) = state.current_run.take() {
            previous_run.cancellation.cancel();
            previous_run.task.abort();
        }
        let cancellation = CancellationToken::new();
        let task = runtime::spawn(Arc::clone(&self.shared).run(trip, cancellation.clone()));
        state.current_run = Some(CurrentRun { cancellation, task });
    }

    /// Sends a trip change that did not come from the frontend, such as a name from reverse
    /// geocoding, and replans it.
    pub fn trip_changed_elsewhere(&self, trip: Trip) {
        self.shared
            .event_sink
            .send_event(PlanningSessionEvent::TripChanged(Box::new(trip.clone())));
        self.trip_changed(trip);
    }

    /// Sends a version of the trip from another device or person to the frontend, and replans it.
    pub fn trip_replaced(&self, trip: Trip) {
        self.shared
            .event_sink
            .send_event(PlanningSessionEvent::TripReplaced(Box::new(trip.clone())));
        self.trip_changed(trip);
    }
}

impl<S: PlanningEventSink, C: LegResultStore, P: JourneyPricer> Drop
    for TripPlanningSession<S, C, P>
{
    fn drop(&mut self) {
        if let Some(run) = self.shared.lock_state().current_run.take() {
            run.cancellation.cancel();
            run.task.abort();
        }
    }
}

impl<S: PlanningEventSink, C: LegResultStore, P: JourneyPricer> SessionShared<S, C, P> {
    /// Locks the state. A panic in another holder leaves the state consistent, because every
    /// section only replaces whole values, so a poisoned lock is used as is.
    fn lock_state(&self) -> MutexGuard<'_, SessionState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Waits for the debounce time, then plans the legs whose inputs changed.
    async fn run(self: Arc<Self>, trip: Trip, cancellation: CancellationToken) {
        runtime::sleep(self.debounce).await;
        let namespace = self.backend.cache_namespace();
        let started = {
            let mut state = self.lock_state();
            if cancellation.is_cancelled() {
                return;
            }
            self.start_run(&mut state, &trip, namespace)
        };
        let run_id = started.run_id;
        let Some(planned) = self.plan_in_order(started, namespace, &cancellation).await else {
            return;
        };

        {
            let state = self.lock_state();
            if cancellation.is_cancelled() {
                return;
            }
            self.event_sink
                .send_event(PlanningSessionEvent::PlanningFinished { run_id });
            drop(state);
        }
        self.plan_extras(run_id, &planned.all, namespace, &cancellation)
            .await;
        self.suggest_nearby_days(run_id, &planned.replanned, namespace, &cancellation)
            .await;
        let mut state = self.lock_state();
        if !cancellation.is_cancelled() {
            state.current_run = None;
        }
    }

    /// Plans the chains of a run and delivers their legs in travel order, because the date of a
    /// chain depends on when the traveller arrives before it. The chains are planned at the same
    /// time on their expected dates. A chain whose date turns out different is planned again.
    /// Returns `None` when the run is cancelled.
    async fn plan_in_order(
        &self,
        started: StartedRun,
        namespace: u64,
        cancellation: &CancellationToken,
    ) -> Option<PlannedRun> {
        let run_id = started.run_id;
        let mut announced = started.announced;
        let plan = |chain: LegChainInput| {
            let backend = Arc::clone(&self.backend);
            let cancellation = cancellation.clone();
            async move {
                let results = backend.plan_chain(&chain, &cancellation).await;
                (chain, results)
            }
        };
        // The first key of each chain that is being planned.
        let mut under_way = FxHashSet::default();
        let mut tasks = FuturesUnordered::new();
        for chain in started.expected {
            under_way.insert(chain.leg_cache_key(namespace, 0));
            tasks.push(plan(chain));
        }

        let mut planned = PlannedRun::default();
        let mut delay = 0;
        loop {
            {
                let mut state = self.lock_state();
                if cancellation.is_cancelled() {
                    return None;
                }
                while let Some(chain) = started.chains.get(planned.all.len()) {
                    let chain = delayed_chain(chain, delay);
                    let keys = chain_keys(&chain, namespace);
                    let cached = self.cached_chain(&mut state, &keys);
                    let changed = cached.is_none()
                        || chain.legs.iter().zip(&keys).any(|(leg, key)| {
                            announced.contains(&leg.arrival_place_id)
                                || !state
                                    .delivered_leg_keys
                                    .contains(&(leg.arrival_place_id, *key))
                        });
                    // A delay that differs from the expected one changes chains that the start
                    // of the run did not announce.
                    if changed {
                        let unannounced: Vec<TripPlaceId> = chain
                            .legs
                            .iter()
                            .map(|leg| leg.arrival_place_id)
                            .filter(|place_id| !announced.contains(place_id))
                            .collect();
                        if !unannounced.is_empty() {
                            announced.extend_from_slice(&unannounced);
                            self.event_sink
                                .send_event(PlanningSessionEvent::PlanningStarted {
                                    run_id,
                                    replanned_arrival_place_ids: unannounced,
                                });
                        }
                    }
                    let Some(cached) = cached else {
                        if under_way.insert(keys[0]) {
                            tasks.push(plan(chain));
                        }
                        break;
                    };
                    if changed {
                        for ((leg, key), cached) in chain.legs.iter().zip(keys).zip(&cached) {
                            self.deliver(&mut state, run_id, leg.arrival_place_id, key, cached);
                        }
                        planned.replanned.push(chain.clone());
                    }
                    let added = added_delay(&chain, cached.iter().map(|cached| &cached.result));
                    if let Some(leg) = chain.legs.last() {
                        state.added_delays.insert(leg.arrival_place_id, added);
                    }
                    delay += added;
                    planned.all.push(chain);
                }
            }
            if planned.all.len() == started.chains.len() {
                return Some(planned);
            }
            let (chain, results) = tasks.next().await?;
            let mut state = self.lock_state();
            if cancellation.is_cancelled() {
                return None;
            }
            under_way.remove(&chain.leg_cache_key(namespace, 0));
            for (index, (leg, result)) in chain.legs.iter().zip(results).enumerate() {
                tracing::info!(run = run_id.0, arrival_place = ?leg.arrival_place_id, "planned leg");
                let key = chain.leg_cache_key(namespace, index);
                let cached = CachedLeg {
                    extras_planned: !matches!(result, LegPlanningResult::Found(_)),
                    result,
                };
                // A result that still waits for its extra searches stays in memory. It goes
                // to the result store when they are done, so the store never holds a leg
                // without them.
                if !cached.extras_pending() {
                    self.result_store.store(key, namespace, &cached.result);
                }
                Self::remember(&mut state, key, cached);
            }
        }
    }

    /// Runs the searches after the main plan for every leg that still waits for them, and sends
    /// each leg's extras as they finish. This covers legs from earlier runs too, because a
    /// newer run can replace one before its extras are done, and the frontend still shows the
    /// leg as waiting. The result goes to the result store with the extras.
    async fn plan_extras(
        &self,
        run_id: PlanningRunId,
        chains: &[LegChainInput],
        namespace: u64,
        cancellation: &CancellationToken,
    ) {
        let tasks = FuturesUnordered::new();
        {
            let state = self.lock_state();
            for chain in chains {
                // A leg joined to others by same-day stops has no pass options.
                let with_pass_options = chain.legs.len() == 1;
                for (index, leg) in chain.legs.iter().enumerate() {
                    let key = chain.leg_cache_key(namespace, index);
                    let Some(cached) = state.cached_results.get(&key) else {
                        continue;
                    };
                    let LegPlanningResult::Found(plan) = &cached.result else {
                        continue;
                    };
                    if cached.extras_planned {
                        continue;
                    }
                    let backend = Arc::clone(&self.backend);
                    let cancellation = cancellation.clone();
                    let (input, plan, arrival_place_id) =
                        (leg.input.clone(), plan.clone(), leg.arrival_place_id);
                    tasks.push(async move {
                        let extras = backend
                            .plan_extras(&input, &plan, with_pass_options, &cancellation)
                            .await;
                        (arrival_place_id, key, extras)
                    });
                }
            }
        }
        let mut tasks = tasks;
        while let Some((arrival_place_id, key, extras)) = tasks.next().await {
            let mut state = self.lock_state();
            if cancellation.is_cancelled() {
                return;
            }
            if let Some(cached) = state.cached_results.get_mut(&key) {
                if let LegPlanningResult::Found(plan) = &mut cached.result {
                    plan.apply_extras(extras.clone());
                }
                cached.extras_planned = true;
                self.result_store.store(key, namespace, &cached.result);
            }
            self.event_sink
                .send_event(PlanningSessionEvent::LegExtrasPlanned {
                    run_id,
                    arrival_place_id,
                    extras: Box::new(extras),
                });
        }
    }

    /// Plans every replanned chain a day earlier and a day later, and suggests the other day
    /// for a leg that is much better there. This runs after `PlanningFinished` and after the
    /// extras, so neither waits for it. The plans of the other days have no extras, which
    /// would double the work for plans that are mostly never shown.
    async fn suggest_nearby_days(
        &self,
        run_id: PlanningRunId,
        chains: &[LegChainInput],
        namespace: u64,
        cancellation: &CancellationToken,
    ) {
        let tasks = FuturesUnordered::new();
        for chain in chains {
            for day_offset in [-1_i8, 1] {
                let Some(shifted) = shifted_chain(chain, day_offset) else {
                    continue;
                };
                let keys: SmallVec<[LegCacheKey; 4]> = (0..shifted.legs.len())
                    .map(|index| shifted.leg_cache_key(namespace, index))
                    .collect();
                let cached: Option<Vec<LegPlanningResult>> = {
                    let mut state = self.lock_state();
                    keys.iter()
                        .map(|key| {
                            self.cached_result(&mut state, *key)
                                .map(|cached| cached.result)
                        })
                        .collect()
                };
                let current_keys: SmallVec<[LegCacheKey; 4]> = (0..chain.legs.len())
                    .map(|index| chain.leg_cache_key(namespace, index))
                    .collect();
                let backend = Arc::clone(&self.backend);
                let cancellation = cancellation.clone();
                tasks.push(async move {
                    let (results, planned) = match cached {
                        Some(results) => (results, false),
                        None => (backend.plan_chain(&shifted, &cancellation).await, true),
                    };
                    (shifted, keys, current_keys, day_offset, results, planned)
                });
            }
        }

        let mut best_by_place: SmallVec<[(TripPlaceId, NearbyDaySuggestion); 8]> = SmallVec::new();
        let mut tasks = tasks;
        while let Some((shifted, keys, current_keys, day_offset, results, planned)) =
            tasks.next().await
        {
            let mut state = self.lock_state();
            if cancellation.is_cancelled() {
                return;
            }
            for (index, (leg, result)) in shifted.legs.iter().zip(results).enumerate() {
                if planned {
                    // The plan of another day has no extras, so it stays in memory. The
                    // store takes only a leg without journeys, which has none to wait for.
                    let found = matches!(result, LegPlanningResult::Found(_));
                    if !found {
                        self.result_store.store(keys[index], namespace, &result);
                    }
                    let cached = CachedLeg {
                        result: result.clone(),
                        extras_planned: !found,
                    };
                    Self::remember(&mut state, keys[index], cached);
                }
                let LegPlanningResult::Found(plan) = result else {
                    continue;
                };
                let current = state
                    .cached_results
                    .get(&current_keys[index])
                    .map(|cached| &cached.result);
                if !is_much_better(current, &plan) {
                    continue;
                }
                let suggestion = NearbyDaySuggestion {
                    day_offset,
                    departure_date: leg.input.departure_date,
                    plan,
                };
                match best_by_place
                    .iter_mut()
                    .find(|(place_id, _)| *place_id == leg.arrival_place_id)
                {
                    Some((_, best))
                        if best.plan.best_journey_cost > suggestion.plan.best_journey_cost =>
                    {
                        *best = suggestion;
                    }
                    Some(_) => {}
                    None => best_by_place.push((leg.arrival_place_id, suggestion)),
                }
            }
        }

        let _state = self.lock_state();
        if cancellation.is_cancelled() {
            return;
        }
        for (arrival_place_id, suggestion) in best_by_place {
            self.event_sink
                .send_event(PlanningSessionEvent::NearbyDaySuggested {
                    run_id,
                    arrival_place_id,
                    suggestion,
                });
        }
    }

    /// Returns a result from memory or else from the result store, keeping it in memory.
    fn cached_result(&self, state: &mut SessionState, key: LegCacheKey) -> Option<CachedLeg> {
        state.cached_results.get(&key).cloned().or_else(|| {
            let cached = CachedLeg {
                result: self.result_store.load(key)?,
                extras_planned: true,
            };
            Self::remember(state, key, cached.clone());
            Some(cached)
        })
    }

    /// Keeps a result in memory, clearing the memory first when it is full.
    fn remember(state: &mut SessionState, key: LegCacheKey, cached: CachedLeg) {
        if state.cached_results.len() >= MAXIMUM_CACHED_LEG_RESULTS {
            state.cached_results.clear();
        }
        state.cached_results.insert(key, cached);
    }

    /// Returns the cached results of a chain, or `None` when one of its legs has none.
    fn cached_chain(
        &self,
        state: &mut SessionState,
        keys: &[LegCacheKey],
    ) -> Option<Vec<CachedLeg>> {
        keys.iter()
            .map(|key| self.cached_result(state, *key))
            .collect()
    }

    /// Starts a run and announces the legs that it expects to replan.
    ///
    /// The expected date of a chain follows from the cached plans of the chains before it, or
    /// else from the delays of the last run. Legs joined by same-day stops are planned as a
    /// chain, and a change to one leg of a chain changes the cache keys of all its legs, so a
    /// chain is always replanned as a whole.
    fn start_run(&self, state: &mut SessionState, trip: &Trip, namespace: u64) -> StartedRun {
        let run_id = PlanningRunId(state.next_run_id);
        state.next_run_id = state.next_run_id.wrapping_add(1);

        let chains = leg_chain_inputs(trip).into_vec();
        // Legs of removed places no longer exist, so their delivered keys go.
        state.delivered_leg_keys.retain(|(place_id, _)| {
            chains
                .iter()
                .flat_map(|chain| &chain.legs)
                .any(|leg| leg.arrival_place_id == *place_id)
        });

        let mut announced = SmallVec::new();
        let mut expected = Vec::new();
        let mut delay = 0;
        for chain in &chains {
            let chain = delayed_chain(chain, delay);
            let keys = chain_keys(&chain, namespace);
            let cached = self.cached_chain(state, &keys);
            delay += match &cached {
                Some(cached) => added_delay(&chain, cached.iter().map(|cached| &cached.result)),
                None => chain
                    .legs
                    .last()
                    .and_then(|leg| state.added_delays.get(&leg.arrival_place_id))
                    .copied()
                    .unwrap_or(0),
            };
            let changed = chain.legs.iter().zip(&keys).any(|(leg, key)| {
                !state
                    .delivered_leg_keys
                    .contains(&(leg.arrival_place_id, *key))
            });
            if changed {
                announced.extend(chain.legs.iter().map(|leg| leg.arrival_place_id));
                if cached.is_none() {
                    expected.push(chain);
                }
            }
        }
        self.event_sink
            .send_event(PlanningSessionEvent::PlanningStarted {
                run_id,
                replanned_arrival_place_ids: announced.to_vec(),
            });
        StartedRun {
            run_id,
            chains,
            announced,
            expected,
        }
    }

    /// Records that the frontend holds a result for a leg and sends it.
    fn deliver(
        &self,
        state: &mut SessionState,
        run_id: PlanningRunId,
        arrival_place_id: TripPlaceId,
        key: LegCacheKey,
        cached: &CachedLeg,
    ) {
        match state
            .delivered_leg_keys
            .iter_mut()
            .find(|(place_id, _)| *place_id == arrival_place_id)
        {
            Some(entry) => entry.1 = key,
            None => state.delivered_leg_keys.push((arrival_place_id, key)),
        }
        self.event_sink
            .send_event(PlanningSessionEvent::LegPlanned {
                run_id,
                arrival_place_id,
                result: cached.result.clone(),
                extras_pending: cached.extras_pending(),
            });
    }
}

/// A run after its start.
struct StartedRun {
    /// Identifies the run.
    run_id: PlanningRunId,
    /// Every chain of the trip, on the dates of the itinerary.
    chains: Vec<LegChainInput>,
    /// Places whose arriving legs the run announced as replanned.
    announced: SmallVec<[TripPlaceId; 16]>,
    /// Changed chains without cached results, on their expected dates.
    expected: Vec<LegChainInput>,
}

/// The chains of a run after their main plans, on the dates they were planned on.
#[derive(Default)]
struct PlannedRun {
    /// Every chain of the trip, changed or not, for the legs that still wait for their extras.
    all: Vec<LegChainInput>,
    /// The chains whose legs the run delivered.
    replanned: Vec<LegChainInput>,
}

/// Returns the cache key of each leg of a chain, in order.
fn chain_keys(chain: &LegChainInput, namespace: u64) -> SmallVec<[LegCacheKey; 4]> {
    (0..chain.legs.len())
        .map(|index| chain.leg_cache_key(namespace, index))
        .collect()
}

/// Smallest gain in cost, in minutes of train travel, for which another day is suggested.
const NEARBY_DAY_MINIMUM_GAIN: u32 = 90;

/// Largest cost of another day, in percent of the current day's cost, for which it is
/// suggested. Together with `NEARBY_DAY_MINIMUM_GAIN`, a small saving on a long leg and a
/// large share of a short one both stay quiet.
const NEARBY_DAY_MAXIMUM_COST_PERCENT: u32 = 85;

/// Returns a chain with every leg moved by a number of days. Picks don't carry over, because
/// they name trains at a time on the original day. Returns `None` at the edge of the calendar.
fn shifted_chain(chain: &LegChainInput, day_offset: i8) -> Option<LegChainInput> {
    let mut shifted = chain.clone();
    for leg in &mut shifted.legs {
        let days = chrono::Days::new(u64::from(day_offset.unsigned_abs()));
        leg.input.departure_date = if day_offset < 0 {
            leg.input.departure_date.checked_sub_days(days)?
        } else {
            leg.input.departure_date.checked_add_days(days)?
        };
        leg.input.chosen_journey = None;
    }
    Some(shifted)
}

/// Returns whether a plan on another day is much better than the current result of a leg,
/// which holds when the current day has no journey or costs at least
/// `NEARBY_DAY_MINIMUM_GAIN` minutes and `100 - NEARBY_DAY_MAXIMUM_COST_PERCENT` percent more.
fn is_much_better(current: Option<&LegPlanningResult>, other: &LegPlan) -> bool {
    match current {
        Some(LegPlanningResult::Found(current)) => {
            let other_cost = other.best_journey_cost;
            let current_cost = current.best_journey_cost;
            other_cost + NEARBY_DAY_MINIMUM_GAIN <= current_cost
                && u64::from(other_cost) * 100
                    <= u64::from(current_cost) * u64::from(NEARBY_DAY_MAXIMUM_COST_PERCENT)
        }
        Some(LegPlanningResult::NoJourneyFound(_)) => true,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use btt_geo::TimeZoneFinder;
    use btt_model::{GeoCoordinates, PlaceStay, TripEdit};
    use tokio::sync::mpsc;

    use super::*;
    use crate::input::tests::{FOUR_CITIES, place_id, trip_with_places};
    use crate::stub::StubBackend;

    /// Forwards events into a channel the test reads from.
    struct ChannelSink(mpsc::UnboundedSender<PlanningSessionEvent>);

    impl PlanningEventSink for ChannelSink {
        fn send_event(&self, event: PlanningSessionEvent) {
            let _ = self.0.send(event);
        }
    }

    fn stub_backend() -> Arc<LegPlanningBackend> {
        static TIME_ZONE_FINDER: OnceLock<Arc<TimeZoneFinder>> = OnceLock::new();
        let finder = TIME_ZONE_FINDER.get_or_init(|| Arc::new(TimeZoneFinder::new()));
        Arc::new(LegPlanningBackend::Stub(StubBackend::new(Arc::clone(
            finder,
        ))))
    }

    fn session() -> (
        TripPlanningSession<ChannelSink>,
        mpsc::UnboundedReceiver<PlanningSessionEvent>,
    ) {
        let (sender, receiver) = mpsc::unbounded_channel();
        let session = TripPlanningSession::new(
            stub_backend(),
            ChannelSink(sender),
            DEFAULT_PLANNING_DEBOUNCE,
        );
        (session, receiver)
    }

    /// Collects the events of one run up to its `PlanningFinished` and the extras of the legs
    /// that were delivered waiting for them.
    async fn events_of_next_run(
        receiver: &mut mpsc::UnboundedReceiver<PlanningSessionEvent>,
    ) -> Vec<PlanningSessionEvent> {
        let mut events = Vec::new();
        let mut finished = false;
        let mut waiting_for_extras = 0_usize;
        while let Some(event) = receiver.recv().await {
            match &event {
                PlanningSessionEvent::PlanningFinished { .. } => finished = true,
                PlanningSessionEvent::LegPlanned {
                    extras_pending: true,
                    ..
                } => waiting_for_extras += 1,
                PlanningSessionEvent::LegExtrasPlanned { .. } => {
                    waiting_for_extras = waiting_for_extras.saturating_sub(1);
                }
                _ => {}
            }
            events.push(event);
            if finished && waiting_for_extras == 0 {
                return events;
            }
        }
        panic!("the session stopped before the run finished");
    }

    fn replanned_places(events: &[PlanningSessionEvent]) -> Vec<TripPlaceId> {
        match &events[0] {
            PlanningSessionEvent::PlanningStarted {
                replanned_arrival_place_ids,
                ..
            } => replanned_arrival_place_ids.clone(),
            other => panic!("expected PlanningStarted, got {other:?}"),
        }
    }

    fn planned_places(events: &[PlanningSessionEvent]) -> Vec<TripPlaceId> {
        let mut places: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                PlanningSessionEvent::LegPlanned {
                    arrival_place_id, ..
                } => Some(*arrival_place_id),
                _ => None,
            })
            .collect();
        places.sort();
        places
    }

    #[tokio::test(start_paused = true)]
    async fn first_run_plans_every_leg() {
        let (session, mut receiver) = session();
        let trip = trip_with_places(&FOUR_CITIES);
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        let expected: Vec<_> = (1..4).map(|index| place_id(&trip, index)).collect();
        assert_eq!(replanned_places(&events), expected);
        assert_eq!(planned_places(&events), expected);
    }

    #[tokio::test(start_paused = true)]
    async fn the_main_results_come_before_the_extras() {
        let (session, mut receiver) = session();
        let trip = trip_with_places(&FOUR_CITIES);
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        let position = |matches: fn(&PlanningSessionEvent) -> bool| -> Vec<usize> {
            events
                .iter()
                .enumerate()
                .filter(|(_, event)| matches(event))
                .map(|(index, _)| index)
                .collect()
        };
        let planned = position(|event| {
            matches!(
                event,
                PlanningSessionEvent::LegPlanned {
                    extras_pending: true,
                    ..
                }
            )
        });
        let finished =
            position(|event| matches!(event, PlanningSessionEvent::PlanningFinished { .. }));
        let extras =
            position(|event| matches!(event, PlanningSessionEvent::LegExtrasPlanned { .. }));
        // Every leg is delivered as waiting for its extras, the run finishes, and only then do
        // the extras of the three legs arrive, one event for each.
        assert_eq!(planned.len(), 3);
        assert_eq!(extras.len(), 3);
        assert!(planned.iter().all(|&index| index < finished[0]));
        assert!(extras.iter().all(|&index| index > finished[0]));
    }

    #[tokio::test(start_paused = true)]
    async fn a_leg_that_still_waits_for_its_extras_gets_them_in_the_next_run() {
        let (session, mut receiver) = session();
        let trip = trip_with_places(&FOUR_CITIES);
        session.trip_changed(trip.clone());
        events_of_next_run(&mut receiver).await;

        // A newer run replaced the run of this leg before its extras were done, which leaves its
        // result in memory without them.
        let vienna = place_id(&trip, 2);
        {
            let namespace = stub_backend().cache_namespace();
            let mut state = session.shared.lock_state();
            for chain in crate::input::leg_chain_inputs(&trip) {
                for (index, leg) in chain.legs.iter().enumerate() {
                    if leg.arrival_place_id == vienna {
                        let key = chain.leg_cache_key(namespace, index);
                        state.cached_results.get_mut(&key).unwrap().extras_planned = false;
                    }
                }
            }
        }
        // The trip is the same, so no leg is planned again, and only the extras of the leg
        // are.
        session.trip_changed(trip.clone());
        let mut events = Vec::new();
        while let Some(event) = receiver.recv().await {
            let is_extras = matches!(event, PlanningSessionEvent::LegExtrasPlanned { .. });
            events.push(event);
            if is_extras {
                break;
            }
        }
        assert_eq!(replanned_places(&events), Vec::new());
        assert_eq!(planned_places(&events), Vec::new());
        let extras: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                PlanningSessionEvent::LegExtrasPlanned {
                    arrival_place_id, ..
                } => Some(*arrival_place_id),
                _ => None,
            })
            .collect();
        assert_eq!(extras, [vienna]);
    }

    #[tokio::test(start_paused = true)]
    async fn changing_nights_replans_only_later_legs() {
        let (session, mut receiver) = session();
        let mut trip = trip_with_places(&FOUR_CITIES);
        session.trip_changed(trip.clone());
        events_of_next_run(&mut receiver).await;

        let vienna = place_id(&trip, 2);
        let two_nights = PlaceStay::Nights(2.try_into().unwrap());
        trip.apply_edit(TripEdit::SetPlaceStay {
            place_id: vienna,
            stay: two_nights,
        })
        .unwrap();
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        assert_eq!(replanned_places(&events), [place_id(&trip, 3)]);
    }

    #[tokio::test(start_paused = true)]
    async fn legs_around_a_same_day_stop_replan_together() {
        let (session, mut receiver) = session();
        let mut trip = trip_with_places(&FOUR_CITIES);
        let berlin = place_id(&trip, 1);
        trip.apply_edit(TripEdit::SetPlaceStay {
            place_id: berlin,
            stay: PlaceStay::SameDay {
                stay_range_override: None,
                prefers_longer_stay: false,
            },
        })
        .unwrap();
        session.trip_changed(trip.clone());
        events_of_next_run(&mut receiver).await;

        // Moving Amsterdam changes only the leg to Berlin, but the leg on from Berlin depends
        // on its arrival, so both are planned again. The leg from Vienna is not.
        let amsterdam = place_id(&trip, 0);
        let haarlem = GeoCoordinates::from_degrees(52.387_4, 4.638_1).unwrap();
        trip.apply_edit(TripEdit::MovePlace {
            place_id: amsterdam,
            coordinates: haarlem,
        })
        .unwrap();
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        assert_eq!(replanned_places(&events), [berlin, place_id(&trip, 2)]);
    }

    /// Places where the train to the second one arrives the next morning.
    const LONG_FIRST_LEG: [(&str, f64, f64); 4] = [
        ("Amsterdam", 52.378_9, 4.900_3),
        ("Athens", 37.992_6, 23.720_9),
        ("Rome", 41.901_0, 12.500_7),
        ("Vienna", 48.185_2, 16.376_1),
    ];

    /// Returns the departure date, in UTC, of the last plan the events deliver for a place.
    fn planned_departure_date(
        events: &[PlanningSessionEvent],
        place_id: TripPlaceId,
    ) -> chrono::NaiveDate {
        let departure = events
            .iter()
            .rev()
            .find_map(|event| match event {
                PlanningSessionEvent::LegPlanned {
                    arrival_place_id,
                    result: LegPlanningResult::Found(plan),
                    ..
                } if *arrival_place_id == place_id => {
                    Some(plan.chosen_journey.first_ride.departure_time)
                }
                _ => None,
            })
            .expect("the leg was delivered");
        chrono::DateTime::from_timestamp(i64::from(departure.0) * 60, 0)
            .unwrap()
            .date_naive()
    }

    /// Returns the places that each announcement of the events names.
    fn announcements(events: &[PlanningSessionEvent]) -> Vec<Vec<TripPlaceId>> {
        events
            .iter()
            .filter_map(|event| match event {
                PlanningSessionEvent::PlanningStarted {
                    replanned_arrival_place_ids,
                    ..
                } => Some(replanned_arrival_place_ids.clone()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_arrival_moves_the_later_legs() {
        let (session, mut receiver) = session();
        let trip = trip_with_places(&LONG_FIRST_LEG);
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        // The trip starts on 1 October with one night at each place. The first train arrives on
        // 2 October, so the next one leaves a day later than the nights alone would give.
        let date = |day| chrono::NaiveDate::from_ymd_opt(2026, 10, day).unwrap();
        assert_eq!(planned_departure_date(&events, place_id(&trip, 2)), date(3));
        assert_eq!(planned_departure_date(&events, place_id(&trip, 3)), date(4));

        // The same trip keeps its dates, so no leg is planned or sent again.
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        assert_eq!(announcements(&events), [Vec::new()]);
        assert_eq!(planned_places(&events), Vec::new());
    }

    #[tokio::test(start_paused = true)]
    async fn a_leg_that_is_no_longer_late_moves_the_later_legs_back() {
        let (session, mut receiver) = session();
        let mut trip = trip_with_places(&LONG_FIRST_LEG);
        session.trip_changed(trip.clone());
        events_of_next_run(&mut receiver).await;

        let athens = place_id(&trip, 1);
        let berlin = GeoCoordinates::from_degrees(52.525_1, 13.369_4).unwrap();
        trip.apply_edit(TripEdit::MovePlace {
            place_id: athens,
            coordinates: berlin,
        })
        .unwrap();
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        let (rome, vienna) = (place_id(&trip, 2), place_id(&trip, 3));
        // The leg to Vienna keeps its places, so it is announced only when the run knows that
        // its date moved.
        assert_eq!(announcements(&events), [vec![athens, rome], vec![vienna]]);
        let date = chrono::NaiveDate::from_ymd_opt(2026, 10, 3).unwrap();
        assert_eq!(planned_departure_date(&events, vienna), date);
    }

    #[tokio::test(start_paused = true)]
    async fn burst_of_edits_leads_to_one_run() {
        let (session, mut receiver) = session();
        let mut trip = trip_with_places(&FOUR_CITIES);
        let berlin = place_id(&trip, 1);
        for step in 0..5 {
            let latitude = 52.0 + f64::from(step) * 0.1;
            let coordinates = GeoCoordinates::from_degrees(latitude, 13.0).unwrap();
            trip.apply_edit(TripEdit::MovePlace {
                place_id: berlin,
                coordinates,
            })
            .unwrap();
            session.trip_changed(trip.clone());
        }
        let events = events_of_next_run(&mut receiver).await;
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, PlanningSessionEvent::PlanningStarted { .. }))
                .count(),
            1
        );
        assert!(
            receiver.try_recv().is_err(),
            "cancelled runs sent no events"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_session_answers_from_the_result_store() {
        /// Stored results, and the keys of loads that found one.
        type MemoryStoreContents = (FxHashMap<LegCacheKey, LegPlanningResult>, Vec<LegCacheKey>);

        /// Keeps results and records the keys of loads that found one.
        #[derive(Clone, Default)]
        struct MemoryStore(Arc<Mutex<MemoryStoreContents>>);

        impl LegResultStore for MemoryStore {
            fn load(&self, key: LegCacheKey) -> Option<LegPlanningResult> {
                let mut contents = self.0.lock().unwrap();
                let found = contents.0.get(&key).cloned();
                if found.is_some() {
                    contents.1.push(key);
                }
                found
            }

            fn store(&self, key: LegCacheKey, _: u64, result: &LegPlanningResult) {
                self.0.lock().unwrap().0.insert(key, result.clone());
            }
        }

        let store = MemoryStore::default();
        let trip = trip_with_places(&FOUR_CITIES);
        for _ in 0..2 {
            let (sender, mut receiver) = mpsc::unbounded_channel();
            let session = TripPlanningSession::with_result_store(
                stub_backend(),
                ChannelSink(sender),
                store.clone(),
                DEFAULT_PLANNING_DEBOUNCE,
            );
            session.trip_changed(trip.clone());
            let events = events_of_next_run(&mut receiver).await;
            assert_eq!(planned_places(&events).len(), 3);
        }
        // The second session loads the three legs from the store. The planning of nearby days
        // loads other keys too.
        let namespace = stub_backend().cache_namespace();
        let loaded = store.0.lock().unwrap().1.clone();
        for chain in crate::input::leg_chain_inputs(&trip) {
            for index in 0..chain.legs.len() {
                assert!(loaded.contains(&chain.leg_cache_key(namespace, index)));
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn undoing_an_edit_answers_from_the_cache() {
        let (session, mut receiver) = session();
        let mut trip = trip_with_places(&FOUR_CITIES);
        session.trip_changed(trip.clone());
        events_of_next_run(&mut receiver).await;

        let berlin = place_id(&trip, 1);
        let original = trip.itinerary.place(berlin).unwrap().coordinates;
        let potsdam = GeoCoordinates::from_degrees(52.391_3, 13.066_8).unwrap();
        trip.apply_edit(TripEdit::MovePlace {
            place_id: berlin,
            coordinates: potsdam,
        })
        .unwrap();
        session.trip_changed(trip.clone());
        events_of_next_run(&mut receiver).await;

        trip.apply_edit(TripEdit::MovePlace {
            place_id: berlin,
            coordinates: original,
        })
        .unwrap();
        session.trip_changed(trip.clone());
        let events = events_of_next_run(&mut receiver).await;
        assert_eq!(planned_places(&events).len(), 2);
    }

    #[test]
    fn only_a_much_better_day_is_suggested() {
        let plan_with_cost = |cost: u32| {
            let LegPlanningResult::Found(mut plan) = stub_backend_plan() else {
                panic!("the stub always finds a journey");
            };
            plan.best_journey_cost = cost;
            plan
        };
        let current = LegPlanningResult::Found(plan_with_cost(1000));
        // 90 minutes and 15% better is enough, less of either isn't.
        assert!(is_much_better(Some(&current), &plan_with_cost(850)));
        assert!(!is_much_better(Some(&current), &plan_with_cost(911)));
        let short = LegPlanningResult::Found(plan_with_cost(400));
        assert!(!is_much_better(Some(&short), &plan_with_cost(330)));
        let none =
            LegPlanningResult::NoJourneyFound(btt_model::NoJourneyReason::NoConnectionInWindow);
        assert!(is_much_better(Some(&none), &plan_with_cost(5000)));
    }

    #[test]
    fn a_shifted_chain_moves_every_leg_and_drops_picks() {
        let trip = trip_with_places(&FOUR_CITIES);
        let chain = crate::input::leg_chain_inputs(&trip)[0].clone();
        let later = shifted_chain(&chain, 1).unwrap();
        assert_eq!(
            later.legs[0].input.departure_date,
            chain.legs[0].input.departure_date.succ_opt().unwrap()
        );
        assert!(later.legs[0].input.chosen_journey.is_none());
    }

    /// Plans the first leg of the four cities with the stub.
    fn stub_backend_plan() -> LegPlanningResult {
        let trip = trip_with_places(&FOUR_CITIES);
        let input = &crate::input::leg_planning_inputs(&trip)[0].input;
        let backend = stub_backend();
        let LegPlanningBackend::Stub(stub) = backend.as_ref() else {
            panic!("the test backend is the stub");
        };
        stub.plan_leg(input)
    }
}
