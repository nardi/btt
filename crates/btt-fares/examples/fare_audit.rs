//! Checks on live prices whether the fares that `price_model.toml` classes as fixed are fixed.
//!
//! A fixed fare is the same on every lookup of a route in one direction, until the tariff changes.
//! Some tariffs also give the two directions different prices. The report groups the prices of runs
//! with one train by operator, category, booking site and route, in either direction. It compares
//! prices in the currency of the booking site, so an exchange rate does not count as a difference.
//! For each operator it shows how many routes have one price only. It then compares the lookups of
//! a route in pairs, and shows the share of equal prices for the pairs that differ in the respect
//! of each column. A pair that differs in more than one respect is left out there.
//!
//! The report shows only what the lookups compared. A booking site that does not ask for a
//! departure time gives equal prices at peak time and off-peak, whatever the fare rules are.
//!
//! Run with `cargo run -p btt-fares --example fare_audit -- <prices.jsonl>`. The design
//! `fare-audit` of the seed run collects suitable prices.

use std::collections::BTreeMap;

use btt_fares::{PriceModel, PricingClass, seed_observations};
use btt_model::{FareKind, PriceObservation, is_peak_departure};

/// The smallest share of routes with one price for which an operator counts as having fixed
/// fares.
const FIXED_SHARE: f64 = 0.98;

/// The fewest routes with more than one lookup for which the report gives a verdict.
const VERDICT_ROUTES: usize = 20;

/// The respects in which two lookups of a route can differ, in the order of the columns.
const RESPECTS: [&str; 4] = ["travel day", "peak time", "direction", "none"];

/// What the report says about one operator.
#[derive(Default)]
struct AuditCount {
    /// The number of routes with more than one lookup.
    routes: usize,
    /// How many of these routes have one price only.
    equal_routes: usize,
    /// How many of the prices the booking site calls a saver fare.
    saver_fares: usize,
    /// The number of compared pairs and of pairs with equal prices, by the entry of `RESPECTS`.
    pairs: [(usize, usize); RESPECTS.len()],
    /// The routes with more than one price.
    differences: Vec<String>,
}

/// Returns the amount and the currency of a price as the booking site gave it.
fn site_price(observation: &PriceObservation) -> (u32, &str) {
    observation
        .original
        .as_ref()
        .map_or((observation.price.0, "EUR"), |original| {
            (original.hundredths, original.currency.as_str())
        })
}

/// Returns the index in `RESPECTS` of the only respect in which two lookups differ, or `None`
/// when they differ in more than one.
fn only_difference(first: &PriceObservation, second: &PriceObservation) -> Option<usize> {
    let (first_run, second_run) = (&first.run, &second.run);
    let differs = [
        first_run.local_departure.date() != second_run.local_departure.date(),
        is_peak_departure(first_run.local_departure)
            != is_peak_departure(second_run.local_departure),
        first_run.from_station != second_run.from_station,
    ];
    match differs.iter().filter(|&&differs| differs).count() {
        0 => Some(RESPECTS.len() - 1),
        1 => differs.iter().position(|&differs| differs),
        _ => None,
    }
}

/// Returns two counts as text, or a dash when there is nothing to count.
fn share_text(equal: usize, total: usize) -> String {
    if total == 0 {
        "-".to_owned()
    } else {
        format!("{equal}/{total}")
    }
}

/// Returns a price with its departure and boarding station, for the list of differences.
fn price_text(lookup: &PriceObservation) -> String {
    let (hundredths, currency) = site_price(lookup);
    format!(
        "{currency} {}.{:02} ({} from {})",
        hundredths / 100,
        hundredths % 100,
        lookup.run.local_departure.format("%Y-%m-%d %H:%M"),
        lookup.run.from_station
    )
}

/// Returns the lookups of each route with a fixed fare, by operator, category, booking site and
/// the two stations in alphabetical order.
fn lookups_by_route<'a>(
    observations: &'a [PriceObservation],
    model: &PriceModel,
) -> BTreeMap<[&'a str; 5], Vec<&'a PriceObservation>> {
    let mut routes: BTreeMap<[&str; 5], Vec<&PriceObservation>> = BTreeMap::new();
    for observation in observations {
        let [ride] = observation.run.rides.as_slice() else {
            continue;
        };
        if model.pricing_of(&ride.operator, &ride.category) != PricingClass::Fixed {
            continue;
        }
        let (from, to) = (&observation.run.from_station, &observation.run.to_station);
        routes
            .entry([
                &ride.operator,
                &ride.category,
                &observation.source,
                from.min(to),
                from.max(to),
            ])
            .or_default()
            .push(observation);
    }
    routes
}

impl AuditCount {
    /// Adds the lookups of one route. `route` names the route in the list of differences.
    fn add_route(&mut self, route: &str, lookups: &[&PriceObservation]) {
        self.saver_fares += lookups
            .iter()
            .filter(|lookup| lookup.fare_kind == FareKind::Saver)
            .count();
        let [first_lookup, others @ ..] = lookups else {
            return;
        };
        if others.is_empty() {
            return;
        }
        self.routes += 1;
        if others
            .iter()
            .all(|lookup| site_price(lookup) == site_price(first_lookup))
        {
            self.equal_routes += 1;
        } else {
            let prices: Vec<String> = lookups.iter().map(|lookup| price_text(lookup)).collect();
            self.differences
                .push(format!("{route}: {}", prices.join(", ")));
        }
        for (index, first) in lookups.iter().enumerate() {
            for second in &lookups[index + 1..] {
                if let Some(respect) = only_difference(first, second) {
                    let (total, equal) = &mut self.pairs[respect];
                    *total += 1;
                    *equal += usize::from(site_price(first) == site_price(second));
                }
            }
        }
    }

    /// Returns whether the fares are fixed, as far as the lookups show.
    fn verdict(&self) -> &'static str {
        // Counts are small enough for `f64`.
        #[expect(clippy::cast_precision_loss)]
        let equal_share = self.equal_routes as f64 / self.routes.max(1) as f64;
        if self.routes < VERDICT_ROUTES {
            "too few routes"
        } else if equal_share >= FIXED_SHARE {
            "fixed"
        } else {
            "not fixed"
        }
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("pass the file with prices");
    let text = std::fs::read_to_string(path).expect("the file with prices is readable");
    let observations = seed_observations(&text).expect("the prices parse");
    let model = PriceModel::prior().expect("the price model loads");
    let mut counts: BTreeMap<&str, AuditCount> = BTreeMap::new();
    for ([operator, category, _, from, to], lookups) in lookups_by_route(&observations, &model) {
        counts
            .entry(operator)
            .or_default()
            .add_route(&format!("{operator} {category}, {from} and {to}"), &lookups);
    }
    print!("{:<24} {:>7} {:>8}", "operator", "savers", "routes");
    for respect in RESPECTS {
        print!(" {respect:>11}");
    }
    println!("  verdict");
    for (operator, count) in &counts {
        print!(
            "{operator:<24} {:>7} {:>8}",
            count.saver_fares,
            share_text(count.equal_routes, count.routes)
        );
        for (total, equal) in count.pairs {
            print!(" {:>11}", share_text(equal, total));
        }
        println!("  {}", count.verdict());
    }
    println!("\nroutes with more than one price");
    for difference in counts.values().flat_map(|count| &count.differences) {
        println!("  {difference}");
    }
}
