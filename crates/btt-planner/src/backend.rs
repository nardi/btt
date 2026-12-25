//! The backends that can plan a leg.

use std::sync::Arc;

use btt_model::{LegExtras, LegPlan, LegPlanningResult, NoJourneyReason};
use chrono::NaiveDate;
use tokio_util::sync::CancellationToken;

use crate::bundle_router::TimetableBundleRouter;
use crate::explanation::LegExplanation;
use crate::input::{LegChainInput, LegPlanningInput};
use crate::operators::OperatorEnd;
use crate::place_search::PlaceIndex;
use crate::pricing::{JourneyPricer, NoPrice};
#[cfg(test)]
use crate::stub::StubBackend;

/// Revision of the planner's results. Cached results are `postcard` bytes, which do not
/// survive a change to the layout of `LegPlanningResult`, and a change to the planning logic
/// makes them stale. Either change raises this number, so the app drops the old results.
const LEG_PLAN_REVISION: u64 = 22;

/// Plans single legs. An enum instead of a trait object, because the set of backends is fixed
/// at compile time.
pub enum LegPlanningBackend<P: JourneyPricer = NoPrice> {
    /// Invents one direct train per leg from the straight-line distance. Only tests use it.
    #[cfg(test)]
    Stub(StubBackend),
    /// Searches journeys with RAPTOR on a timetable bundle.
    TimetableBundle(Arc<TimetableBundleRouter<P>>),
}

impl<P: JourneyPricer> LegPlanningBackend<P> {
    /// Returns a value that separates this backend's cached results from other backends'.
    ///
    /// The bundle backend includes the bundle version, so a new version never returns results
    /// from the old one. Every backend includes `LEG_PLAN_REVISION`, so results of an older
    /// planner are never read back either.
    pub fn cache_namespace(&self) -> u64 {
        let backend = match self {
            #[cfg(test)]
            Self::Stub(_) => 1,
            Self::TimetableBundle(router) => (2 << 32) | u64::from(router.bundle_version()),
        };
        (LEG_PLAN_REVISION << 40) | backend
    }

    /// Returns the index of the places that a local search finds, or `None` for a backend
    /// without a timetable.
    pub fn place_index(&self) -> Option<&PlaceIndex> {
        match self {
            #[cfg(test)]
            Self::Stub(_) => None,
            Self::TimetableBundle(router) => Some(router.place_index()),
        }
    }

    /// Returns the version of the timetable bundle the backend plans with, or zero for a
    /// backend that has none.
    pub fn bundle_version(&self) -> u32 {
        match self {
            #[cfg(test)]
            Self::Stub(_) => 0,
            Self::TimetableBundle(router) => router.bundle_version(),
        }
    }

    /// Returns the feeds that went into the timetable as name, license and address, or nothing
    /// for a backend without a timetable.
    pub fn feed_attributions(&self) -> Vec<(&str, &str, &str)> {
        match self {
            #[cfg(test)]
            Self::Stub(_) => Vec::new(),
            Self::TimetableBundle(router) => router.feed_attributions().collect(),
        }
    }

    /// Returns the first and last day, both inclusive, that the timetable covers. A backend
    /// without a timetable has no limit.
    pub fn validity_window(&self) -> Option<(NaiveDate, NaiveDate)> {
        match self {
            #[cfg(test)]
            Self::Stub(_) => None,
            Self::TimetableBundle(router) => Some(router.validity_window()),
        }
    }

    /// Returns the listed operators that have no trains on the last days of the timetable, or
    /// nothing for a backend without a timetable.
    pub fn operator_ends(&self) -> &[OperatorEnd] {
        match self {
            #[cfg(test)]
            Self::Stub(_) => &[],
            Self::TimetableBundle(router) => router.operator_ends(),
        }
    }

    /// Plans one leg.
    ///
    /// The bundle backend searches on a blocking thread and stops early when the cancellation
    /// token fires. The caller drops whatever a cancelled search returns.
    pub async fn plan_leg(
        &self,
        input: &LegPlanningInput,
        cancellation: &CancellationToken,
    ) -> LegPlanningResult {
        match self {
            #[cfg(test)]
            Self::Stub(stub) => {
                // The stub answers in microseconds, so it never needs to stop early.
                let _ = cancellation;
                stub.plan_leg(input)
            }
            Self::TimetableBundle(router) => {
                let router = Arc::clone(router);
                let input = input.clone();
                let cancellation = cancellation.clone();
                let search = crate::runtime::run_blocking(move || {
                    router.plan_leg(&input, || cancellation.is_cancelled())
                });
                search.await.unwrap_or(LegPlanningResult::NoJourneyFound(
                    NoJourneyReason::BackendUnavailable,
                ))
            }
        }
    }

    /// Runs the searches that follow the main plan of a leg, which find its cheaper and faster
    /// journey and its journeys on pass days. They take longer than the main plan, so the
    /// caller delivers the main plan first. The stub finds nothing, and a search that fails
    /// finds nothing either.
    ///
    /// `with_pass_options` is false for a leg joined to others by same-day stops.
    pub async fn plan_extras(
        &self,
        input: &LegPlanningInput,
        plan: &LegPlan,
        with_pass_options: bool,
        cancellation: &CancellationToken,
    ) -> LegExtras {
        match self {
            #[cfg(test)]
            Self::Stub(_) => {
                let _ = (input, with_pass_options, cancellation);
                plan.extras_without_changes()
            }
            Self::TimetableBundle(router) => {
                let router = Arc::clone(router);
                let input = input.clone();
                let owned_plan = plan.clone();
                let cancellation = cancellation.clone();
                crate::runtime::run_blocking(move || {
                    router.plan_extras(&input, &owned_plan, with_pass_options, || {
                        cancellation.is_cancelled()
                    })
                })
                .await
                .unwrap_or_else(|_| plan.extras_without_changes())
            }
        }
    }

    /// Plans the legs of a chain joined by same-day stops, one result per leg. The stub plans
    /// each leg on its own.
    pub async fn plan_chain(
        &self,
        chain: &LegChainInput,
        cancellation: &CancellationToken,
    ) -> Vec<LegPlanningResult> {
        match self {
            #[cfg(test)]
            Self::Stub(stub) => {
                let _ = cancellation;
                chain
                    .legs
                    .iter()
                    .map(|leg| stub.plan_leg(&leg.input))
                    .collect()
            }
            Self::TimetableBundle(router) => {
                let router = Arc::clone(router);
                let chain = chain.clone();
                let leg_count = chain.legs.len();
                let cancellation = cancellation.clone();
                let search = crate::runtime::run_blocking(move || {
                    router.plan_chain(&chain, || cancellation.is_cancelled())
                });
                search.await.unwrap_or_else(|_| {
                    vec![
                        LegPlanningResult::NoJourneyFound(NoJourneyReason::BackendUnavailable);
                        leg_count
                    ]
                })
            }
        }
    }

    /// Plans one leg and explains the result, for problem reports. The stub has nothing to
    /// explain beyond its result.
    pub async fn explain_leg(&self, input: &LegPlanningInput) -> LegExplanation {
        match self {
            #[cfg(test)]
            Self::Stub(stub) => LegExplanation::without_search(stub.plan_leg(input)),
            Self::TimetableBundle(router) => {
                let router = Arc::clone(router);
                let input = input.clone();
                crate::runtime::run_blocking(move || router.explain_leg(&input))
                    .await
                    .unwrap_or_else(|_| {
                        LegExplanation::without_search(LegPlanningResult::NoJourneyFound(
                            NoJourneyReason::BackendUnavailable,
                        ))
                    })
            }
        }
    }

    /// Returns a short name of the backend, for problem reports.
    pub fn kind_name(&self) -> &'static str {
        match self {
            #[cfg(test)]
            Self::Stub(_) => "stub",
            Self::TimetableBundle(_) => "timetable bundle",
        }
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the two backends on the only leg of a trip from Berlin to Hamburg.

    use std::sync::Arc;

    use btt_geo::TimeZoneFinder;
    use btt_model::LegPlanningResult;
    use chrono::NaiveDate;
    use tokio_util::sync::CancellationToken;

    use crate::backend::LegPlanningBackend;
    use crate::bundle_router::TimetableBundleRouter;
    use crate::bundle_testing::{BERLIN_AND_HAMBURG, berlin_hamburg_bundle};
    use crate::input::{LegPlanningInput, leg_planning_inputs};
    use crate::input_testing::trip_with_places;
    use crate::pricing::NoPrice;
    use crate::stub::StubBackend;

    /// Returns a backend that searches the bundle of one train.
    fn bundle_backend() -> LegPlanningBackend {
        let router = TimetableBundleRouter::from_loaded(
            berlin_hamburg_bundle(),
            Arc::new(TimeZoneFinder::new()),
            NoPrice,
        );
        LegPlanningBackend::TimetableBundle(Arc::new(router))
    }

    /// Returns the planning input of the leg from Berlin to Hamburg.
    fn leg_input() -> LegPlanningInput {
        leg_planning_inputs(&trip_with_places(&BERLIN_AND_HAMBURG))[0]
            .input
            .clone()
    }

    /// The bundle backend finds the train of the leg.
    #[tokio::test]
    async fn the_bundle_backend_plans_a_leg() {
        let backend = bundle_backend();
        let result = backend
            .plan_leg(&leg_input(), &CancellationToken::new())
            .await;
        let LegPlanningResult::Found(plan) = &result else {
            panic!("The leg has a journey, not {result:?}.");
        };
        assert_eq!(plan.chosen_journey.first_ride.train_label.category, "ICE");

        // The explanation for a problem report contains the same plan.
        let explanation = backend.explain_leg(&leg_input()).await;
        assert_eq!(explanation.result, result);
        assert!(!explanation.ranked_journeys.is_empty());
    }

    /// The backend describes the timetable that it plans with.
    #[test]
    fn the_bundle_backend_describes_its_timetable() {
        let backend = bundle_backend();
        let first_day = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
        let last_day = NaiveDate::from_ymd_opt(2026, 10, 7).unwrap();
        assert_eq!(backend.validity_window(), Some((first_day, last_day)));
        assert_eq!(backend.bundle_version(), 1);
        assert!(backend.place_index().is_some());
        assert!(backend.operator_ends().is_empty());
        assert_eq!(backend.kind_name(), "timetable bundle");
    }

    /// The stub backend, which has no timetable.
    mod without_timetable {
        use std::sync::Arc;

        use btt_geo::TimeZoneFinder;

        use crate::backend::LegPlanningBackend;
        use crate::pricing::NoPrice;
        use crate::stub::StubBackend;

        /// Returns a stub backend.
        fn stub_backend() -> LegPlanningBackend<NoPrice> {
            LegPlanningBackend::Stub(StubBackend::new(Arc::new(TimeZoneFinder::new())))
        }

        /// A backend without a timetable has no places, no operators and no validity window.
        #[test]
        fn it_has_nothing_to_describe() {
            let backend = stub_backend();
            assert_eq!(backend.validity_window(), None);
            assert_eq!(backend.bundle_version(), 0);
            assert!(backend.place_index().is_none());
            assert!(backend.operator_ends().is_empty());
            assert!(backend.feed_attributions().is_empty());
            assert_eq!(backend.kind_name(), "stub");
        }
    }

    /// Each backend has its own namespace in the result cache.
    ///
    /// The app never reads a result of one backend as a result of another.
    #[test]
    fn each_backend_has_its_own_cache_namespace() {
        let stub: LegPlanningBackend =
            LegPlanningBackend::Stub(StubBackend::new(Arc::new(TimeZoneFinder::new())));
        assert_ne!(stub.cache_namespace(), bundle_backend().cache_namespace());
    }
}
