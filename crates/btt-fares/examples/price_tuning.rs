//! Tunes the priors of the price model by cross-validation on a file of live prices.
//!
//! The observations are split into five folds by a hash of their route, so a route is never in the
//! training and the test part at once. Both directions of a route are in the same fold. The shipped
//! model learns online from the training part of each fold, as in the app, and predicts the test
//! part. The split is repeated with several seeds of the hash to make the scores less noisy.
//!
//! The report shows the median error as a factor, the mean absolute error of the log price, the
//! share of test prices inside the range and the mean negative log density of the log price under
//! the predicted normal distribution, which rewards a range that is both narrow and right. It also
//! shows the mean width of the range on the log scale and the share of ranges that are narrow
//! enough to show as one amount. The last two columns are the share of errors of at most 1 percent
//! and of at most 5 percent.
//!
//! `BTT_FOLD_BY` selects the folds, by `route`, `operator`, `country` or `repeated`. With
//! `repeated`, there is one split. Its test part holds the last lookup of each route that the
//! file has more than one price for, and its training part holds all other prices.
//!
//! `BTT_CONFIG` names a file to use in place of the shipped `price_model.toml`.
//!
//! Run `cargo run --release -p btt-fares --example price_tuning -- <prices.jsonl> [mode]`, where
//! the mode is `variants` (the default), `tune`, `tune-density`, `score`, `groups` or `fare-rise`.
//!
//! The mode `fare-rise` takes a factor, such as 1.06. It multiplies every fixed fare by the factor
//! on the first days of the next year, and shows the mean error of each operator after the model
//! has learned from some of the new prices.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use btt_fares::{PriceModel, PricingClass, seed_observations};
use btt_model::{EuroCents, PriceObservation};
use chrono::NaiveDate;

#[path = "shared/evaluation.rs"]
mod evaluation;

/// The text of the shipped configuration.
const SHIPPED_CONFIG: &str = include_str!("../../../data/fares/price_model.toml");

/// Number of folds.
const FOLDS: u64 = 5;

/// Number of different splits into folds.
const SPLITS: u64 = 3;

/// Half the width of the 80 percent range in standard deviations.
const INTERVAL_HALF_WIDTH: f64 = 1.281_551_565_5;

/// The largest error of the log price that counts as exact.
const EXACT_LIMIT: f64 = 0.01;

/// The largest error of the log price that counts as close.
const CLOSE_LIMIT: f64 = 0.05;

/// The numbers of new prices per operator that the mode `fare-rise` compares.
const NEW_PRICE_COUNTS: [usize; 4] = [0, 3, 10, 30];

/// Errors and hits of the predictions for the test parts.
#[derive(Default, Clone)]
struct Score {
    /// Absolute errors of the log price.
    errors: Vec<f64>,
    /// Negative log densities of the log price.
    densities: Vec<f64>,
    /// How many test prices fell inside the range.
    inside: usize,
    /// Widths of the ranges on the log scale, the log of the high end minus the log of the low
    /// end.
    widths: Vec<f64>,
    /// How many ranges were narrow enough to show as one amount.
    narrow: usize,
}

impl Score {
    /// Adds a prediction of the log price as a mean and a standard deviation.
    fn add(&mut self, log_price: f64, mean: f64, standard_deviation: f64) {
        let error = (log_price - mean).abs();
        self.errors.push(error);
        let z = error / standard_deviation;
        self.densities
            .push(0.5 * z * z + standard_deviation.ln() + 0.5 * (2.0 * std::f64::consts::PI).ln());
        self.inside += usize::from(error <= INTERVAL_HALF_WIDTH * standard_deviation);
        let width = 2.0 * INTERVAL_HALF_WIDTH * standard_deviation;
        self.widths.push(width);
        let low = (mean - INTERVAL_HALF_WIDTH * standard_deviation).exp();
        let high = (mean + INTERVAL_HALF_WIDTH * standard_deviation).exp();
        self.narrow += usize::from(evaluation::is_narrow(low, high));
    }

    /// Returns the mean absolute error of the log price.
    fn mean_error(&self) -> f64 {
        mean(&self.errors)
    }

    /// Returns the mean negative log density.
    fn mean_density(&self) -> f64 {
        mean(&self.densities)
    }

    /// Prints the score as one row.
    fn print(&self, name: &str) {
        let mut errors = self.errors.clone();
        errors.sort_by(f64::total_cmp);
        let median = errors.get(errors.len() / 2).copied().unwrap_or(0.0);
        // Counts are small enough for `f64`.
        #[expect(clippy::cast_precision_loss)]
        let (inside, narrow) = (
            self.inside as f64 / self.errors.len().max(1) as f64,
            self.narrow as f64 / self.errors.len().max(1) as f64,
        );
        println!(
            "{name:<44} {:>5} {:>7.3}x {:>7.4} {:>6.1}% {:>7.4} {:>7.4} {:>6.1}% {:>5.0}% {:>5.0}%",
            self.errors.len(),
            median.exp(),
            self.mean_error(),
            inside * 100.0,
            self.mean_density(),
            mean(&self.widths),
            narrow * 100.0,
            self.share_within(EXACT_LIMIT) * 100.0,
            self.share_within(CLOSE_LIMIT) * 100.0,
        );
    }

    /// Returns the share of the predictions with an error of the log price up to a limit.
    fn share_within(&self, limit: f64) -> f64 {
        // Counts are small enough for `f64`.
        #[expect(clippy::cast_precision_loss)]
        let share = self.errors.iter().filter(|error| **error <= limit).count() as f64
            / self.errors.len().max(1) as f64;
        share
    }
}

/// Returns the mean of some values, or 0 for none.
fn mean(values: &[f64]) -> f64 {
    // Counts are small enough for `f64`.
    #[expect(clippy::cast_precision_loss)]
    let count = values.len().max(1) as f64;
    values.iter().sum::<f64>() / count
}

/// An observation with what the report groups it by.
struct Labelled {
    /// The live price.
    observation: PriceObservation,
    /// The country, the operator, the kind the shipped model gives the run and the pricing
    /// class of the model.
    groups: [String; 4],
    /// Whether this is the last lookup of a route that has more than one price. Such a price
    /// forms the test part of the folds `Folds::RepeatedRoute`.
    last_of_repeated_route: bool,
}

impl Labelled {
    /// Returns whether the fare of the run is fixed.
    fn is_fixed(&self) -> bool {
        self.groups[3] == format!("pricing {}", PricingClass::Fixed.text())
    }
}

/// Returns the first seed of the splits, from `BTT_SPLIT_OFFSET`, so a tuned configuration can
/// be checked on splits it was not tuned on.
fn split_offset() -> u64 {
    std::env::var("BTT_SPLIT_OFFSET")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

/// How the prices are split into folds.
#[derive(Clone, Copy)]
enum Folds {
    /// A route is in one fold only.
    Route,
    /// An operator is in one fold only, so the test part holds operators the training part has
    /// no price of.
    Operator,
    /// A country is in one fold only, so the test part holds countries the training part has no
    /// price of.
    Country,
    /// One fold, whose test part holds the last lookup of each route with more than one price.
    /// The training part has an earlier price of every route in the test part.
    RepeatedRoute,
}

impl Folds {
    /// Returns the number of splits and the number of folds in each split.
    fn counts(self) -> (u64, u64) {
        match self {
            Self::RepeatedRoute => (1, 1),
            Self::Route | Self::Operator | Self::Country => (SPLITS, FOLDS),
        }
    }
}

/// Returns the folds that `BTT_FOLD_BY` names, `route`, `operator`, `country` or `repeated`,
/// by route when unset.
fn folds_from_environment() -> Folds {
    match std::env::var("BTT_FOLD_BY").as_deref() {
        Ok("operator") => Folds::Operator,
        Ok("country") => Folds::Country,
        Ok("repeated") => Folds::RepeatedRoute,
        _ => Folds::Route,
    }
}

/// Returns whether an observation is in the test part of a fold in one split.
fn in_test_part(labelled: &Labelled, split: u64, fold: u64, folds: Folds) -> bool {
    match folds {
        Folds::RepeatedRoute => labelled.last_of_repeated_route,
        Folds::Route | Folds::Operator | Folds::Country => fold_of(labelled, split, folds) == fold,
    }
}

/// Returns the fold of an observation in one split, by a hash of what the folds group by.
fn fold_of(labelled: &Labelled, split: u64, folds: Folds) -> u64 {
    let mut hasher = DefaultHasher::new();
    (split + split_offset()).hash(&mut hasher);
    let run = &labelled.observation.run;
    match folds {
        // The model uses the last price of a route in both directions, so both directions are in
        // the same fold.
        Folds::Route => {
            let mut stations = [&run.from_station, &run.to_station];
            stations.sort_unstable();
            stations.hash(&mut hasher);
        }
        Folds::Operator => run
            .rides
            .iter()
            .map(|ride| &ride.operator)
            .collect::<Vec<_>>()
            .hash(&mut hasher),
        Folds::Country | Folds::RepeatedRoute => labelled.groups[0].hash(&mut hasher),
    }
    hasher.finish() % FOLDS
}

/// Scores a configuration over every split, with one score for all prices and one per group.
fn score(
    config_text: &str,
    observations: &[Labelled],
    folds: Folds,
) -> (Score, BTreeMap<String, Score>) {
    let mut total = Score::default();
    let mut groups: BTreeMap<String, Score> = BTreeMap::new();
    let (splits, fold_count) = folds.counts();
    for split in 0..splits {
        for fold in 0..fold_count {
            let mut model = PriceModel::with_config(config_text).expect("the configuration loads");
            for labelled in observations
                .iter()
                .filter(|labelled| !in_test_part(labelled, split, fold, folds))
            {
                model.observe(&labelled.observation);
            }
            for labelled in observations
                .iter()
                .filter(|labelled| in_test_part(labelled, split, fold, folds))
            {
                let observation = &labelled.observation;
                let rides = evaluation::route_facts(&observation.run);
                let Some(estimate) = model.estimate(&rides) else {
                    continue;
                };
                let mean = estimate.median.ln();
                let standard_deviation =
                    (estimate.high.ln() - estimate.low.ln()) / (2.0 * INTERVAL_HALF_WIDTH);
                let log_price = observation.price.euro().ln();
                total.add(log_price, mean, standard_deviation);
                for group in &labelled.groups {
                    groups.entry(group.clone()).or_default().add(
                        log_price,
                        mean,
                        standard_deviation,
                    );
                }
            }
        }
    }
    (total, groups)
}

/// Returns a configuration with some values changed, each named by its dotted path such as
/// `spread.country`.
fn configured(base: &str, changes: &[(&str, f64)]) -> String {
    let mut table: toml::Table = toml::from_str(base).expect("the configuration parses");
    for (path, value) in changes {
        let mut parts: Vec<&str> = path.split('.').collect();
        let last = parts.pop().expect("a path has a name");
        let mut current = &mut table;
        for part in parts {
            current = current
                .entry(part)
                .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                .as_table_mut()
                .expect("the path leads through tables");
        }
        current.insert(last.to_owned(), toml::Value::Float(*value));
    }
    toml::to_string(&table).expect("the configuration serializes")
}

/// Returns a value of a configuration by its dotted path, or 0 when it is missing.
fn value_of(config_text: &str, path: &str) -> f64 {
    let table: toml::Table = toml::from_str(config_text).expect("the configuration parses");
    let mut current = &toml::Value::Table(table);
    for part in path.split('.') {
        match current.get(part) {
            Some(next) => current = next,
            None => return 0.0,
        }
    }
    // Integers in the configuration are small, such as a weight of 20.
    #[expect(clippy::cast_precision_loss)]
    let value = current
        .as_float()
        .or_else(|| current.as_integer().map(|value| value as f64))
        .unwrap_or(0.0);
    value
}

/// The values the tuning tries, by their dotted path.
const TUNED: [&str; 34] = [
    "noise.standard_deviation",
    "noise.prior_weight",
    "noise.kind_weight",
    "noise.operator_weight",
    "outlier_limit",
    "default_shift_kilometres",
    "global.intercept_standard_deviation",
    "global.slope_standard_deviation",
    "spread.country",
    "spread.country_slope",
    "spread.operator",
    "spread.operator_slope",
    "spread.operator_base",
    "spread.operator_curve",
    "spread.kind",
    "spread.kind_slope",
    "spread.country_kind",
    "spread.category",
    "spread.border",
    "spread.base",
    "spread.country_base",
    "spread.country_curve",
    "spread.country_category",
    "spread.border_base",
    "spread.border_operator",
    "spread.operator_knot",
    "spread.operator_year",
    "length_tariff.level",
    "length_tariff.knot",
    "length_tariff.year",
    "length_tariff.noise",
    "length_tariff.tariff_share",
    "length_tariff.other_fare",
    "interval_share",
];

/// Scores a configuration with folds by route and with folds by operator.
fn score_both(config_text: &str, observations: &[Labelled]) -> (Score, Score) {
    (
        score(config_text, observations, Folds::Route).0,
        score(config_text, observations, Folds::Operator).0,
    )
}

/// The share that the score on operators without prices counts with in the tuning, next to the
/// score on routes without prices.
const OPERATOR_SHARE: f64 = 0.5;

/// Tunes the values in `TUNED` one at a time, keeping a change when it lowers the objective,
/// for a few rounds over all of them. The objective is the mean error, or the mean negative log
/// density, of the folds by route plus `OPERATOR_SHARE` of that of the folds by operator.
fn tune(observations: &[Labelled], start: String, by_density: bool) {
    let measure = |score: &Score| {
        if by_density {
            score.mean_density()
        } else {
            score.mean_error()
        }
    };
    let objective =
        |(route, operator): &(Score, Score)| measure(route) + OPERATOR_SHARE * measure(operator);
    let print = |(route, operator): &(Score, Score), name: &str| {
        route.print(&format!("{name}, routes"));
        operator.print(&format!("{name}, operators"));
    };
    let mut config = start;
    let mut best = score_both(&config, observations);
    print(&best, "start");
    for round in 0..3 {
        let mut improved = false;
        for path in TUNED {
            // The mean error tunes the terms, and the density then tunes the noise, which
            // mostly sets the width of the range. The interval share is reported below.
            if path == "interval_share" || by_density != path.starts_with("noise.") {
                continue;
            }
            let current = value_of(&config, path);
            let candidates: Vec<f64> = if current == 0.0 {
                vec![0.05, 0.1, 0.2, 0.4]
            } else {
                [0.0, 0.5, 0.7, 1.4, 2.0]
                    .iter()
                    .map(|factor| current * factor)
                    .collect()
            };
            for candidate in candidates {
                // Only optional terms can drop out, and a noise of 0 is not valid.
                if candidate == 0.0 && !path.starts_with("spread.") {
                    continue;
                }
                let changed = configured(&config, &[(path, candidate)]);
                let Ok(_) = PriceModel::with_config(&changed) else {
                    continue;
                };
                let trial = score_both(&changed, observations);
                if objective(&trial) < objective(&best) - 1e-4 {
                    print(&trial, &format!("{round}: {path} = {candidate:.4}"));
                    best = trial;
                    config = changed;
                    improved = true;
                }
            }
        }
        if !improved {
            break;
        }
    }
    if let Ok(path) = std::env::var("BTT_TUNED_OUT") {
        std::fs::write(path, &config).expect("the tuned configuration writes");
    }
    println!("\nfinal values");
    for path in TUNED {
        println!("  {path} = {:.4}", value_of(&config, path));
    }
    // The width of the range: the interval share that holds 80 percent of the test prices.
    println!("\nrange width");
    for share in [0.6, 0.65, 0.7, 0.75, 0.8] {
        let trial = score_both(
            &configured(&config, &[("interval_share", share)]),
            observations,
        );
        print(&trial, &format!("interval_share = {share}"));
    }
}

/// The configurations the variant mode compares, each as changes to the shipped one. Each
/// leaves out one group of terms, and the last is the reference model of `docs/price-model.md`,
/// with hand-set spreads and without the terms of countries and borders.
fn variants() -> Vec<(&'static str, Vec<(&'static str, f64)>)> {
    vec![
        ("shipped", vec![]),
        (
            "without base fares",
            vec![("spread.base", 0.0), ("spread.country_base", 0.0)],
        ),
        ("without country curve", vec![("spread.country_curve", 0.0)]),
        (
            "without country category",
            vec![("spread.country_category", 0.0)],
        ),
        ("without regional levels", vec![("spread.region_kind", 0.0)]),
        (
            "without operator knots",
            vec![("spread.operator_knot", 0.0)],
        ),
        (
            "without corrections of length tariffs in their year",
            vec![("length_tariff.level", 0.0), ("length_tariff.knot", 0.0)],
        ),
        (
            "with a fixed border surcharge",
            vec![
                ("spread.border", 0.2),
                ("spread.border_base", 0.0),
                ("spread.border_operator", 0.0),
            ],
        ),
        (
            "without kind and operator noise",
            vec![("noise.kind_weight", 0.0), ("noise.operator_weight", 0.0)],
        ),
        (
            "reference",
            vec![
                ("outlier_limit", 3.0),
                ("default_shift_kilometres", 10.0),
                ("noise.kind_weight", 0.0),
                ("noise.operator_weight", 0.0),
                ("global.intercept_standard_deviation", 0.2),
                ("global.slope_standard_deviation", 0.05),
                ("spread.country_slope", 0.1),
                ("spread.country_base", 0.0),
                ("spread.country_curve", 0.0),
                ("spread.operator", 0.15),
                ("spread.country_kind", 0.1),
                ("spread.category", 0.1),
                ("spread.country_category", 0.0),
                ("spread.base", 0.0),
                ("spread.border", 0.2),
                ("spread.border_base", 0.0),
                ("spread.border_operator", 0.0),
                ("spread.operator_knot", 0.0),
                ("spread.operator_year", 0.0),
            ],
        ),
    ]
}

/// Marks the last price of each route that has more than one price, in the order of the file,
/// which is the order of lookup.
fn mark_last_of_repeated_routes(observations: &mut [Labelled]) {
    let mut by_route: BTreeMap<(&str, &str), Vec<usize>> = BTreeMap::new();
    for (index, labelled) in observations.iter().enumerate() {
        let run = &labelled.observation.run;
        by_route
            .entry((run.from_station.as_str(), run.to_station.as_str()))
            .or_default()
            .push(index);
    }
    let last_indices: Vec<usize> = by_route
        .into_values()
        .filter(|indices| indices.len() > 1)
        .filter_map(|indices| indices.last().copied())
        .collect();
    for index in last_indices {
        observations[index].last_of_repeated_route = true;
    }
}

/// Returns an observation with its price multiplied by a factor and another day of lookup.
fn raised(observation: &PriceObservation, factor: f64, day: NaiveDate) -> PriceObservation {
    let mut raised = observation.clone();
    raised.price = EuroCents::from_euro(observation.price.euro() * factor);
    raised.looked_up_on = day;
    raised
}

/// Prints the mean error of each operator with fixed fares after a rise of its fares at the start
/// of the next year, for each number of new prices in `NEW_PRICE_COUNTS`. The model learns from
/// the training part of a fold at the old prices first. The new prices are from routes in the
/// training part, and the errors are from the test part.
fn print_errors_after_fare_rise(config_text: &str, observations: &[Labelled], factor: f64) {
    let last_day = observations
        .iter()
        .map(|labelled| labelled.observation.looked_up_on)
        .max()
        .expect("the file has prices");
    let day = NaiveDate::from_ymd_opt(chrono::Datelike::year(&last_day) + 1, 1, 5)
        .expect("the day exists");
    let mut errors: BTreeMap<&str, [Vec<f64>; NEW_PRICE_COUNTS.len()]> = BTreeMap::new();
    for (split, fold) in (0..SPLITS).flat_map(|split| (0..FOLDS).map(move |fold| (split, fold))) {
        let mut model = PriceModel::with_config(config_text).expect("the configuration loads");
        let (test, training): (Vec<&Labelled>, Vec<&Labelled>) = observations
            .iter()
            .partition(|labelled| in_test_part(labelled, split, fold, Folds::Route));
        for labelled in &training {
            model.observe(&labelled.observation);
        }
        model.advance_to(day);
        let mut training_of_operator: BTreeMap<&str, Vec<&Labelled>> = BTreeMap::new();
        for labelled in training.into_iter().filter(|labelled| labelled.is_fixed()) {
            training_of_operator
                .entry(&labelled.groups[1])
                .or_default()
                .push(labelled);
        }
        for (operator, mut own) in training_of_operator {
            // A hash of the route selects routes of every length.
            own.sort_by_key(|labelled| {
                let mut hasher = DefaultHasher::new();
                let run = &labelled.observation.run;
                (split, fold, &run.from_station, &run.to_station).hash(&mut hasher);
                hasher.finish()
            });
            let mut model = model.clone();
            let mut learned = 0;
            for (position, count) in NEW_PRICE_COUNTS.into_iter().enumerate() {
                for labelled in own.iter().take(count).skip(learned) {
                    model.observe(&raised(&labelled.observation, factor, day));
                }
                learned = count;
                for labelled in test
                    .iter()
                    .filter(|labelled| labelled.groups[1] == operator && labelled.is_fixed())
                {
                    let rides = evaluation::route_facts(&labelled.observation.run);
                    let estimate = model.estimate(&rides).expect("the run has rides");
                    let log_price = (labelled.observation.price.euro() * factor).ln();
                    errors.entry(operator).or_default()[position]
                        .push((estimate.median.ln() - log_price).abs());
                }
            }
        }
    }
    print!("{:<44} {:>5}", "mean error by new prices", "count");
    for count in NEW_PRICE_COUNTS {
        print!(" {count:>7}");
    }
    println!();
    for (operator, by_count) in errors {
        print!("{operator:<44} {:>5}", by_count[0].len());
        for errors in by_count {
            print!(" {:>7.4}", mean(&errors));
        }
        println!();
    }
}

/// Prints the header of a table of scores.
fn print_header() {
    println!(
        "{:<44} {:>5} {:>8} {:>7} {:>7} {:>7} {:>7} {:>7} {:>6} {:>6}",
        "configuration",
        "count",
        "median",
        "mean",
        "inside",
        "density",
        "width",
        "narrow",
        "exact",
        "close"
    );
}

fn main() {
    let path = std::env::args().nth(1).expect("pass a file of live prices");
    let mode = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "variants".to_owned());
    let text = std::fs::read_to_string(&path).expect("the file reads");
    let config = std::env::var("BTT_CONFIG").map_or_else(
        |_| SHIPPED_CONFIG.to_owned(),
        |path| std::fs::read_to_string(path).expect("the configuration reads"),
    );
    let prior = PriceModel::prior().expect("the model files load");
    let mut observations: Vec<Labelled> = seed_observations(&text)
        .expect("the file parses")
        .into_iter()
        .filter(|observation| observation.price.euro() >= 0.5)
        .filter_map(|observation| {
            let rides = evaluation::route_facts(&observation.run);
            let estimate = prior.estimate(&rides)?;
            let longest = rides
                .iter()
                .max_by(|a, b| a.distance_kilometres.total_cmp(&b.distance_kilometres))?;
            let groups = [
                format!("country {}", estimate.country.as_deref().unwrap_or("??")),
                format!("operator {}", longest.operator),
                format!("kind {:?}", estimate.kind),
                format!("pricing {}", estimate.pricing.text()),
            ];
            Some(Labelled {
                observation,
                groups,
                last_of_repeated_route: false,
            })
        })
        .collect();
    mark_last_of_repeated_routes(&mut observations);
    println!(
        "{} prices in {FOLDS} folds by route, {SPLITS} splits",
        observations.len()
    );
    print_header();
    match mode.as_str() {
        "tune" | "tune-density" => {
            // The search writes its result to `BTT_TUNED_OUT`.
            tune(&observations, config, mode == "tune-density");
        }
        "score" => {
            let (total, _) = score(&config, &observations, folds_from_environment());
            total.print("all");
        }
        "fare-rise" => {
            let factor = std::env::args()
                .nth(3)
                .and_then(|text| text.parse().ok())
                .expect("pass a factor for the fares");
            print_errors_after_fare_rise(&config, &observations, factor);
        }
        "groups" => {
            let (total, groups) = score(&config, &observations, folds_from_environment());
            total.print("all");
            for (name, group) in groups {
                group.print(&name);
            }
        }
        _ => {
            for (name, changes) in variants() {
                let (route, operator) = score_both(&configured(&config, &changes), &observations);
                route.print(&format!("{name}, routes"));
                operator.print(&format!("{name}, operators"));
            }
        }
    }
}
