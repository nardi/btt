//! The seed run of the price model: prices rides picked across the timetable bundle on the
//! booking sites, and writes each live price as a line of JSON for `data/fares/price_seed.jsonl`.
//!
//! `BTT_PRICE_SEED_OUT` names the output file and starts the run when the app starts. The app
//! exits when the run is done. `BTT_PRICE_SEED_RIDES` sets the rides per operator, 20 by
//! default, and `BTT_PRICE_SEED_OPERATORS` can name the operators as a comma-separated list.
//! `BTT_PRICE_SEED_DAYS` sets the days ahead of the departures and `BTT_PRICE_SEED_RANDOM` the
//! seed of the random choice of rides. `BTT_PRICE_SEED_DESIGN` names how the rides are picked, by
//! the names of `FareSampleDesign::from_text`. `BTT_PRICE_SEED_SITES` can name the booking sites to
//! ask, as a comma-separated list of the names that `site_name` returns. The run then sends no
//! request to any other site. Without it, a cross-border train can lead to the booking site of
//! another operator than the one that `BTT_PRICE_SEED_OPERATORS` names.
//! The run does not touch the app's database, so the seed and the traveller's own prices stay
//! apart.

use std::collections::VecDeque;
use std::io::Write as _;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use btt_model::{
    LiveQuoteRequest, PriceObservation, StrategyKind, TicketPreferences, TicketProduct, TripPlaceId,
};
use btt_planner::{FareSampleDesign, FareSampleRide, LegPlanningBackend};
use rustc_hash::FxHashMap;
use smol_str::SmolStr;
use tauri::{AppHandle, Manager as _};

use crate::booking_links::BookingSite;
use crate::state::AppState;
use crate::ticket_report::{LiveQuoteOutcome, site_name};

/// Environment variable that names the output file and starts the run.
const OUTPUT_VARIABLE: &str = "BTT_PRICE_SEED_OUT";

/// Environment variable with the number of rides per operator.
const RIDES_VARIABLE: &str = "BTT_PRICE_SEED_RIDES";

/// Environment variable with the operators to sample, as a comma-separated list.
const OPERATORS_VARIABLE: &str = "BTT_PRICE_SEED_OPERATORS";

/// Environment variable with the days between today and the departures, as a comma-separated
/// list.
const DAYS_VARIABLE: &str = "BTT_PRICE_SEED_DAYS";

/// Environment variable with the seed of the random choice of rides, so a second run can pick
/// other rides than the first.
const RANDOM_SEED_VARIABLE: &str = "BTT_PRICE_SEED_RANDOM";

/// Environment variable with the design that picks the rides, `stop-patterns` by default.
const DESIGN_VARIABLE: &str = "BTT_PRICE_SEED_DESIGN";

/// Environment variable with the names of the booking sites that the run can ask, as a
/// comma-separated list. All sites by default.
const SITES_VARIABLE: &str = "BTT_PRICE_SEED_SITES";

/// Operators whose trains a booking site with live prices sells, by the ids of
/// `data/operators.toml` or, for operators the file does not list, the name the app derives from
/// their agency.
const DEFAULT_OPERATORS: &[&str] = &[
    "db-fernverkehr",
    "db-regio",
    "oebb",
    "sbb",
    "bls",
    "sob",
    "sncf",
    "lyria",
    "trenitalia",
    "italo",
    "ns",
    "pkp-intercity",
    "cd",
    "regiojet",
    "dsb",
    "sj",
    "snalltaget",
    "european-sleeper",
    "mav",
    "renfe",
    "iryo",
    "eurostar",
    "polregio",
    "koleje-mazowieckie",
    "koleje-slaskie",
    "koleje-wielkopolskie",
    "koleje-dolnoslaskie",
];

/// Days between today and the departures the run picks, so the seed holds prices bought at
/// several distances from the departure.
const DAYS_AHEAD: &[u64] = &[3, 10, 21, 40];

/// How often a ride is tried while its site pauses requests after a failure.
const MAXIMUM_ATTEMPTS: u8 = 3;

/// How long the run leaves a site alone after it paused requests. The sites pause for fifteen
/// minutes after a failure.
const PAUSE_WAIT: Duration = Duration::from_mins(16);

/// What the environment variables set for a seed run.
struct SeedRunSettings {
    /// How the rides are picked.
    design: FareSampleDesign,
    /// The number of rides per operator, or of routes in the design `FareAudit`.
    per_operator: usize,
    /// The operators to sample.
    operators: Vec<String>,
    /// The names of the booking sites that the run can ask. When empty, it can ask all sites.
    sites: Vec<String>,
    /// The days between today and the departures.
    days_ahead: Vec<u64>,
    /// The seed of the random choice of rides.
    random_seed: u64,
}

impl SeedRunSettings {
    /// Reads the settings, or returns `None` when the design is not known.
    fn from_environment() -> Option<Self> {
        // Returns the entries of a variable with a comma-separated list.
        let list = |variable: &str| -> Vec<String> {
            std::env::var(variable)
                .unwrap_or_default()
                .split(',')
                .map(|entry| entry.trim().to_owned())
                .filter(|entry| !entry.is_empty())
                .collect()
        };
        let mut operators = list(OPERATORS_VARIABLE);
        if operators.is_empty() {
            operators = DEFAULT_OPERATORS.iter().map(|&id| id.to_owned()).collect();
        }
        let mut days_ahead: Vec<u64> = list(DAYS_VARIABLE)
            .iter()
            .filter_map(|days| days.parse().ok())
            .collect();
        if days_ahead.is_empty() {
            days_ahead = DAYS_AHEAD.to_vec();
        }
        Some(Self {
            design: match std::env::var(DESIGN_VARIABLE) {
                Ok(name) => FareSampleDesign::from_text(&name)?,
                Err(_) => FareSampleDesign::StopPatterns,
            },
            per_operator: std::env::var(RIDES_VARIABLE)
                .ok()
                .and_then(|rides| rides.parse().ok())
                .unwrap_or(20),
            operators,
            sites: list(SITES_VARIABLE),
            days_ahead,
            random_seed: std::env::var(RANDOM_SEED_VARIABLE)
                .ok()
                .and_then(|seed| seed.parse().ok())
                .unwrap_or(0x5EED),
        })
    }
}

/// Starts the seed run when `BTT_PRICE_SEED_OUT` is set.
pub fn start(app: &AppHandle) {
    let Some(path) = std::env::var_os(OUTPUT_VARIABLE) else {
        return;
    };
    tauri::async_runtime::spawn(run_seed(app.clone(), path));
}

/// Picks the rides, looks up their prices one after the other and writes the prices, then
/// exits the app.
async fn run_seed(app: AppHandle, path: std::ffi::OsString) {
    let state = app.state::<AppState>();
    let backend = state.current_backend();
    let Some(LegPlanningBackend::TimetableBundle(router)) = backend.as_deref() else {
        tracing::error!("the seed run needs a timetable bundle");
        app.exit(1);
        return;
    };
    let Some(settings) = SeedRunSettings::from_environment() else {
        tracing::error!("seed run: the design is not known");
        app.exit(1);
        return;
    };
    let today = crate::commands::today_utc();
    let days: Vec<_> = settings
        .days_ahead
        .iter()
        .filter_map(|&days| today.checked_add_days(chrono::Days::new(days)))
        .collect();
    let operators: Vec<&str> = settings.operators.iter().map(String::as_str).collect();
    let samples = router.fare_sample_rides(
        settings.design,
        &operators,
        settings.per_operator,
        &days,
        settings.random_seed,
    );
    tracing::info!(rides = samples.len(), "seed run: picked rides");
    let Ok(mut output) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        tracing::error!("seed run: the output file does not open");
        app.exit(1);
        return;
    };
    let mut queue = lookup_queue(&state, &samples, today);
    queue.retain(|(_, request, _)| is_site_allowed(&request.booking_link, &settings.sites));
    // The moment until which the site of each operator pauses requests.
    let mut paused_until: FxHashMap<SmolStr, Instant> = FxHashMap::default();
    let (mut asked, mut priced) = (0, 0);
    while let Some((operator, request, attempts)) = queue.pop_front() {
        let now = Instant::now();
        let waiting =
            |operator: &SmolStr| paused_until.get(operator).is_some_and(|&until| until > now);
        if waiting(&operator) {
            // When every ride left waits for a paused site, the run waits for the first site to
            // open again.
            if queue.iter().all(|(other, ..)| waiting(other)) {
                let first_open = paused_until.values().filter(|&&until| until > now).min();
                if let Some(&until) = first_open {
                    tokio::time::sleep_until(until.into()).await;
                }
            }
            queue.push_back((operator, request, attempts));
            continue;
        }
        asked += 1;
        let (outcome, answer) = crate::ticket_report::look_up(&state, &request).await;
        tracing::info!(operator = %operator, ?outcome, "seed run: looked up");
        log_missing_price(&request, &outcome, answer);
        let paused =
            matches!(&outcome, LiveQuoteOutcome::Failed { error } if error.contains("paused"));
        if paused && attempts < MAXIMUM_ATTEMPTS {
            paused_until.insert(operator.clone(), Instant::now() + PAUSE_WAIT);
            queue.push_back((operator, request, attempts + 1));
            continue;
        }
        let (LiveQuoteOutcome::Quoted { price, fare_kind }, Some(run)) = (outcome, request.run)
        else {
            continue;
        };
        let observation = PriceObservation {
            run,
            price: price.low,
            original: price.original,
            looked_up_on: today,
            source: price.source.name,
            fare_kind,
        };
        if let Ok(line) = serde_json::to_string(&observation) {
            let _ = writeln!(output, "{line}");
            priced += 1;
        }
    }
    tracing::info!(asked, priced, "seed run: done");
    app.exit(0);
}

/// Returns whether the run can ask the booking site of a link. An empty list allows every site.
fn is_site_allowed(booking_link: &str, sites: &[String]) -> bool {
    sites.is_empty()
        || BookingSite::of(booking_link)
            .is_some_and(|site| sites.iter().any(|name| name == site_name(site)))
}

/// Logs the planned trip and what the site answered when a lookup ends without a price, to find
/// why it gave none.
fn log_missing_price(
    request: &LiveQuoteRequest,
    outcome: &LiveQuoteOutcome,
    answer: Option<serde_json::Value>,
) {
    if matches!(
        outcome,
        LiveQuoteOutcome::NoMatchingTrip | LiveQuoteOutcome::Failed { .. }
    ) {
        tracing::info!(
            search = ?request.site_search,
            rides = request.ride_count,
            answer = %answer.map(|answer| answer.to_string()).unwrap_or_default(),
            "seed run: no price"
        );
    }
}

/// Returns the live price request of every ride a booking site can price, with the operator of
/// the ride and the number of tries so far. The operators take turns, so a site that pauses after
/// a failure has time to recover while the others go on.
fn lookup_queue(
    state: &AppState,
    samples: &[FareSampleRide],
    today: chrono::NaiveDate,
) -> VecDeque<(SmolStr, LiveQuoteRequest, u8)> {
    let preferences = TicketPreferences::default();
    // The live price request of each ride, by operator.
    let mut requests_by_operator: Vec<(SmolStr, Vec<LiveQuoteRequest>)> = Vec::new();
    for sample in samples {
        let Some(ride) =
            btt_ticketing::ride_input(TripPlaceId(NonZeroU32::MIN), &sample.ride, &sample.stations)
        else {
            continue;
        };
        let operator = ride.train_label.operator.clone();
        let plan = btt_ticketing::plan_tickets(
            &btt_ticketing::TicketRequest {
                rides: vec![ride],
                traveller: None,
                preferences: &preferences,
                today,
            },
            &state.fare_data,
            &state.price_book,
        );
        let Some(request) = plan
            .strategies
            .iter()
            .filter(|strategy| strategy.kind == StrategyKind::SingleTickets)
            .flat_map(|strategy| &strategy.items)
            .find(|item| item.product == TicketProduct::SingleTicket)
            .and_then(|item| item.live_quote_request.clone())
        else {
            continue;
        };
        match requests_by_operator
            .iter_mut()
            .find(|(known, _)| *known == operator)
        {
            Some((_, requests)) => requests.push(request),
            None => requests_by_operator.push((operator, vec![request])),
        }
    }
    let mut queue: VecDeque<(SmolStr, LiveQuoteRequest, u8)> = VecDeque::new();
    let longest = requests_by_operator
        .iter()
        .map(|(_, requests)| requests.len())
        .max()
        .unwrap_or(0);
    for turn in 0..longest {
        for (operator, requests) in &requests_by_operator {
            if let Some(request) = requests.get(turn) {
                queue.push_back((operator.clone(), request.clone(), 0));
            }
        }
    }
    queue
}

#[cfg(test)]
mod tests {
    use super::is_site_allowed;

    #[test]
    fn a_run_asks_only_the_sites_that_it_names() {
        let ns = "https://www.ns.nl/en/tickets/order/buy-tickets?travelDate=2027-01-05";
        let db = "https://int.bahn.de/en/buchung/fahrplan/suche#sts=true";
        let sites = ["NS fares".to_owned()];
        assert!(is_site_allowed(ns, &sites));
        assert!(!is_site_allowed(db, &sites));
        assert!(!is_site_allowed("https://example.org", &sites));
        assert!(is_site_allowed(db, &[]));
    }
}
