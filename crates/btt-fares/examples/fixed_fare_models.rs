//! Compares ways to predict fixed fares, by the share of fares they predict exactly and by their
//! size.
//!
//! A fixed fare follows from a tariff, so a prediction is right or wrong and the mean error says
//! little. The report counts a prediction as exact when it is within 1 percent or 1 cent of the
//! live price. A price that no model predicts can be stored in a table, so the report adds to
//! the size of a model the number of station pairs that it would still need the table for.
//!
//! The candidates are in `Candidate`. The prices are split into folds in two ways. With folds by
//! route, the test part holds routes that the training part does not have, in either direction.
//! With folds by station, it holds the runs from or to a station that no run in the training part
//! uses. The report also shows each candidate with part of the training prices, which tells
//! whether more prices would help, and the difference from the shipped model with its 95 percent
//! interval from resampled routes.
//!
//! Run with `cargo run --release -p btt-fares --example fixed_fare_models -- <prices.jsonl>
//! [pairs.csv]`. The second file comes from the example `station_pair_counts` of `btt-planner`.
//! Without it, the report leaves out the size of the table.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use btt_fares::{PriceModel, PricingClass, seed_observations};
use btt_model::PriceObservation;

#[path = "shared/evaluation.rs"]
mod evaluation;

/// Number of folds.
const FOLDS: u64 = 5;

/// Number of different splits into folds.
const SPLITS: u64 = 3;

/// Shares of the training part for the learning curve, in percent.
const TRAINING_PERCENTAGES: [u64; 4] = [25, 50, 75, 100];

/// Number of resamples of the routes for the interval of a difference.
const RESAMPLES: u64 = 1000;

/// The fewest equal prices in a distance step for which the step counts as certain.
const CERTAIN_STEP_PRICES: usize = 3;

/// The number of operator terms of the shipped model apart from the category terms: the offset,
/// the slope, the base and the curve.
const SHIPPED_OPERATOR_TERMS: usize = 4;

/// A way to predict a fixed fare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Candidate {
    /// The price model of the app.
    Shipped,
    /// The price of the ride with the nearest distance of the same operator.
    NearestPrice,
    /// A table per operator with one price per range of distances.
    DistanceSteps,
}

/// Every candidate with its name in the report.
const CANDIDATES: [(Candidate, &str); 3] = [
    (Candidate::Shipped, "shipped"),
    (Candidate::NearestPrice, "nearest price"),
    (Candidate::DistanceSteps, "distance steps"),
];

/// How the prices are split into folds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folds {
    /// A route is in one fold only, in either direction.
    Route,
    /// A station is in one fold only. The test part holds the runs with a station of the fold.
    Station,
}

/// A live price of a single train with a fixed fare.
struct FixedFare {
    /// The live price.
    observation: PriceObservation,
    /// The price in euro.
    euro: f64,
    /// Length of the ride along its line, in kilometres.
    kilometres: f64,
}

impl FixedFare {
    /// Returns the operator of the train.
    fn operator(&self) -> &str {
        &self.observation.run.rides[0].operator
    }

    /// Returns the two stations in alphabetical order, so both directions have the same route.
    fn route(&self) -> (&str, &str) {
        let run = &self.observation.run;
        (
            run.from_station.as_str().min(&run.to_station),
            run.from_station.as_str().max(&run.to_station),
        )
    }

    /// Returns whether the fare is in the test part of a fold.
    fn in_test_part(&self, folds: Folds, split: u64, fold: u64) -> bool {
        let (first, second) = self.route();
        match folds {
            Folds::Route => hash_of(&(split, first, second)) % FOLDS == fold,
            Folds::Station => {
                hash_of(&(split, first)) % FOLDS == fold
                    || hash_of(&(split, second)) % FOLDS == fold
            }
        }
    }
}

/// A predicted fare.
struct Prediction {
    /// The price in euro.
    euro: f64,
    /// Whether the candidate presents the price as certain.
    certain: bool,
}

/// How one prediction of a test price ended.
struct Outcome {
    /// The number of the fare in the list of all fares.
    fare: usize,
    /// Whether the prediction was exact.
    exact: bool,
    /// Whether the prediction was within 5 percent.
    close: bool,
    /// Whether the candidate presented the price as certain.
    certain: bool,
}

/// One price for a range of distances.
struct DistanceStep {
    /// The shortest distance of a price in the step, in kilometres.
    shortest: f64,
    /// The longest distance of a price in the step, in kilometres.
    longest: f64,
    /// The most frequent price in the step, in euro.
    euro: f64,
    /// The number of prices in the step.
    prices: usize,
    /// How many prices in the step differ from the price of the step.
    different_prices: usize,
}

/// Returns a hash that is the same on every run.
fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Returns whether a predicted price is within 1 percent or 1 cent of the live price.
fn is_exact(predicted: f64, live: f64) -> bool {
    // The small extra amount keeps a difference of exactly 1 cent inside.
    (predicted - live).abs() <= (0.01 * live).max(0.010_001)
}

/// Splits the fares of one operator into distance steps. The split has the lowest number of
/// steps plus prices that differ from their step.
fn fit_distance_steps(fares: &[&FixedFare]) -> Vec<DistanceStep> {
    let mut points: Vec<(f64, f64)> = fares
        .iter()
        .map(|fare| (fare.kilometres, fare.euro))
        .collect();
    points.sort_by(|first, second| first.0.total_cmp(&second.0));
    // The best split of the first points: its cost, and the start and the price of its last step.
    let mut best: Vec<(usize, usize, f64)> = vec![(0, 0, 0.0)];
    for end in 1..=points.len() {
        // How many points of the last step have the price of each point in it. The step grows
        // towards shorter distances.
        let mut equal_prices = vec![0; end];
        let mut most_frequent = (0, 0.0);
        let mut lowest = (usize::MAX, 0, 0.0);
        for start in (0..end).rev() {
            for other in start..end {
                if is_exact(points[start].1, points[other].1) {
                    equal_prices[start] += 1;
                    if other != start {
                        equal_prices[other] += 1;
                    }
                    if equal_prices[other] > most_frequent.0 {
                        most_frequent = (equal_prices[other], points[other].1);
                    }
                }
            }
            if equal_prices[start] > most_frequent.0 {
                most_frequent = (equal_prices[start], points[start].1);
            }
            let cost = best[start].0 + 1 + (end - start - most_frequent.0);
            if cost < lowest.0 {
                lowest = (cost, start, most_frequent.1);
            }
        }
        best.push(lowest);
    }
    let mut steps = Vec::new();
    let mut end = points.len();
    while end > 0 {
        let (_, start, euro) = best[end];
        let different_prices = points[start..end]
            .iter()
            .filter(|&&(_, other)| !is_exact(euro, other))
            .count();
        steps.push(DistanceStep {
            shortest: points[start].0,
            longest: points[end - 1].0,
            euro,
            prices: end - start,
            different_prices,
        });
        end = start;
    }
    steps.reverse();
    steps
}

/// A candidate that has learned from the training part of a fold.
enum TrainedCandidate<'a> {
    /// The price model of the app.
    Shipped(Box<PriceModel>),
    /// The training fares of each operator.
    NearestPrice(BTreeMap<&'a str, Vec<&'a FixedFare>>),
    /// The distance steps of each operator, in the order of the distance.
    DistanceSteps(BTreeMap<&'a str, Vec<DistanceStep>>),
}

impl<'a> TrainedCandidate<'a> {
    /// Learns from training fares. The shipped model also learns from `other_prices`, the prices
    /// of runs without a fixed fare, as it does in the app.
    fn train(
        candidate: Candidate,
        training: &[&'a FixedFare],
        other_prices: &[PriceObservation],
    ) -> Self {
        let mut by_operator: BTreeMap<&str, Vec<&FixedFare>> = BTreeMap::new();
        for &fare in training {
            by_operator.entry(fare.operator()).or_default().push(fare);
        }
        match candidate {
            Candidate::Shipped => {
                let mut model = PriceModel::prior().expect("the price model loads");
                for observation in other_prices
                    .iter()
                    .chain(training.iter().map(|fare| &fare.observation))
                {
                    model.observe(observation);
                }
                Self::Shipped(Box::new(model))
            }
            Candidate::NearestPrice => Self::NearestPrice(by_operator),
            Candidate::DistanceSteps => Self::DistanceSteps(
                by_operator
                    .into_iter()
                    .map(|(operator, fares)| (operator, fit_distance_steps(&fares)))
                    .collect(),
            ),
        }
    }

    /// Predicts a fare, or returns `None` when the candidate knows no price of the operator.
    fn predict(&self, fare: &FixedFare) -> Option<Prediction> {
        match self {
            Self::Shipped(model) => {
                let estimate = model.estimate(&evaluation::route_facts(&fare.observation.run))?;
                Some(Prediction {
                    euro: estimate.median,
                    certain: evaluation::is_narrow(estimate.low, estimate.high),
                })
            }
            Self::NearestPrice(by_operator) => {
                let distance_to = |known: &FixedFare| (known.kilometres - fare.kilometres).abs();
                let nearest = by_operator
                    .get(fare.operator())?
                    .iter()
                    .min_by(|first, second| distance_to(first).total_cmp(&distance_to(second)))?;
                Some(Prediction {
                    euro: nearest.euro,
                    certain: false,
                })
            }
            Self::DistanceSteps(by_operator) => {
                let distance_to = |step: &DistanceStep| {
                    (step.shortest - fare.kilometres)
                        .max(fare.kilometres - step.longest)
                        .max(0.0)
                };
                let step = by_operator
                    .get(fare.operator())?
                    .iter()
                    .min_by(|first, second| distance_to(first).total_cmp(&distance_to(second)))?;
                Some(Prediction {
                    euro: step.euro,
                    certain: step.prices >= CERTAIN_STEP_PRICES
                        && step.different_prices == 0
                        && distance_to(step) == 0.0,
                })
            }
        }
    }

    /// Returns the number of learned values that belong to one operator. The terms that the
    /// shipped model shares between operators are not counted.
    fn size(&self, operator: &str, categories: usize) -> usize {
        match self {
            Self::Shipped(_) => SHIPPED_OPERATOR_TERMS + categories,
            Self::NearestPrice(by_operator) => by_operator.get(operator).map_or(0, Vec::len),
            Self::DistanceSteps(by_operator) => by_operator.get(operator).map_or(0, Vec::len),
        }
    }
}

/// The prices that the report uses.
struct Prices {
    /// The prices of the runs with one train that has a fixed fare.
    fares: Vec<FixedFare>,
    /// The prices of all other runs.
    other: Vec<PriceObservation>,
}

/// Predicts the test part of every fold with a candidate that has seen a share of the training
/// part. The share is a sample of routes. Every fold has its own thread.
fn outcomes_of(
    candidate: Candidate,
    prices: &Prices,
    folds: Folds,
    training_percentage: u64,
) -> Vec<Outcome> {
    let fares = &prices.fares;
    let fold_outcomes = &|split: u64, fold: u64| {
        let training: Vec<&FixedFare> = fares
            .iter()
            .filter(|fare| !fare.in_test_part(folds, split, fold))
            .filter(|fare| hash_of(&("training", split, fare.route())) % 100 < training_percentage)
            .collect();
        let trained = TrainedCandidate::train(candidate, &training, &prices.other);
        fares
            .iter()
            .enumerate()
            .filter(|(_, fare)| fare.in_test_part(folds, split, fold))
            .map(|(number, fare)| {
                // A fare without a prediction counts as a miss.
                let prediction = trained.predict(fare);
                let matches =
                    |test: &dyn Fn(&Prediction) -> bool| prediction.as_ref().is_some_and(test);
                Outcome {
                    fare: number,
                    exact: matches(&|prediction| is_exact(prediction.euro, fare.euro)),
                    close: matches(&|prediction| {
                        (prediction.euro / fare.euro).ln().abs() <= 1.05_f64.ln()
                    }),
                    certain: matches(&|prediction| prediction.certain),
                }
            })
            .collect::<Vec<Outcome>>()
    };
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..SPLITS)
            .flat_map(|split| (0..FOLDS).map(move |fold| (split, fold)))
            .map(|(split, fold)| scope.spawn(move || fold_outcomes(split, fold)))
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().expect("the fold is predicted"))
            .collect()
    })
}

/// Returns the share of outcomes that pass a test, or `NaN` when there are none.
fn share<'a>(
    outcomes: impl IntoIterator<Item = &'a Outcome>,
    test: impl Fn(&Outcome) -> bool,
) -> f64 {
    let (mut passed, mut total) = (0.0, 0.0);
    for outcome in outcomes {
        total += 1.0;
        passed += f64::from(u8::from(test(outcome)));
    }
    passed / total
}

/// Returns a share as a percentage, or a dash when there is nothing to count.
fn percentage(share: f64) -> String {
    if share.is_nan() {
        "-".to_owned()
    } else {
        format!("{:.0}%", share * 100.0)
    }
}

/// Returns the 95 percent interval of the difference in the share of exact predictions between a
/// candidate and the shipped model. Every resample draws routes with replacement, and keeps all
/// predictions of a route together.
fn difference_interval(
    fares: &[FixedFare],
    outcomes: &[Outcome],
    shipped: &[Outcome],
) -> (f64, f64) {
    // The sum of the differences and the number of predictions of each route.
    let mut by_route: BTreeMap<(&str, &str, &str), (f64, f64)> = BTreeMap::new();
    for (outcome, reference) in outcomes.iter().zip(shipped) {
        let fare = &fares[outcome.fare];
        let (first, second) = fare.route();
        let entry = by_route
            .entry((fare.operator(), first, second))
            .or_default();
        entry.0 += f64::from(u8::from(outcome.exact)) - f64::from(u8::from(reference.exact));
        entry.1 += 1.0;
    }
    let routes: Vec<(f64, f64)> = by_route.into_values().collect();
    let mut differences: Vec<f64> = (0..RESAMPLES)
        .map(|resample| {
            let (sum, count) = (0..routes.len())
                .map(|draw| {
                    let index = hash_of(&("resample", resample, draw)) % routes.len() as u64;
                    routes[usize::try_from(index).expect("the index is below the number of routes")]
                })
                .fold((0.0, 0.0), |total, route| {
                    (total.0 + route.0, total.1 + route.1)
                });
            sum / count
        })
        .collect();
    differences.sort_by(f64::total_cmp);
    (
        differences[differences.len() * 25 / 1000],
        differences[differences.len() * 975 / 1000],
    )
}

/// Reads the number of station pairs with a fixed fare of each operator from the output of
/// `station_pair_counts`. The categories of an operator are added up, so a pair that two
/// categories serve counts twice.
fn read_pair_counts(path: &str, model: &PriceModel) -> BTreeMap<String, usize> {
    let text = std::fs::read_to_string(path).expect("the file with station pairs is readable");
    let mut pairs = BTreeMap::new();
    for line in text.lines().skip(1) {
        let columns: Vec<&str> = line.split(',').collect();
        let [operator, category, count, ..] = columns.as_slice() else {
            panic!("A line of station pairs has too few columns: {line}.");
        };
        if model.pricing_of(operator, category) == PricingClass::Fixed {
            *pairs.entry((*operator).to_owned()).or_default() += count
                .parse::<usize>()
                .expect("the number of pairs is a number");
        }
    }
    pairs
}

/// Reads the live prices and separates the fixed fares from the others.
fn read_prices(path: &str, model: &PriceModel) -> Prices {
    let text = std::fs::read_to_string(path).expect("the file with prices is readable");
    let (fixed, other) = seed_observations(&text)
        .expect("the prices parse")
        .into_iter()
        .partition::<Vec<_>, _>(|observation| {
            matches!(observation.run.rides.as_slice(), [ride]
                if model.pricing_of(&ride.operator, &ride.category) == PricingClass::Fixed)
        });
    let fares = fixed
        .into_iter()
        .map(|observation| FixedFare {
            euro: observation.price.euro(),
            kilometres: f64::from(observation.run.rides[0].distance_metres) / 1000.0,
            observation,
        })
        .collect();
    Prices { fares, other }
}

/// Prints the shares of each candidate for one way to split the prices into folds. Returns the
/// outcomes in the order of `CANDIDATES`.
fn print_comparison(prices: &Prices, folds: Folds) -> Vec<Vec<Outcome>> {
    println!("\nfolds by {folds:?}, whole training part");
    println!(
        "{:<16} {:>6} {:>10} {:>14} {:>16} {:>22}",
        "candidate",
        "exact",
        "within 5%",
        "shown certain",
        "certain, exact",
        "exact against shipped"
    );
    let mut all_outcomes: Vec<Vec<Outcome>> = Vec::new();
    for (candidate, name) in CANDIDATES {
        let outcomes = outcomes_of(candidate, prices, folds, 100);
        let shipped = all_outcomes.first().unwrap_or(&outcomes);
        let (low, high) = difference_interval(&prices.fares, &outcomes, shipped);
        println!(
            "{name:<16} {:>6} {:>10} {:>14} {:>16} {:>22}",
            percentage(share(&outcomes, |outcome| outcome.exact)),
            percentage(share(&outcomes, |outcome| outcome.close)),
            percentage(share(&outcomes, |outcome| outcome.certain)),
            percentage(share(
                outcomes.iter().filter(|outcome| outcome.certain),
                |outcome| outcome.exact
            )),
            format!("{:+.0} to {:+.0} points", low * 100.0, high * 100.0),
        );
        all_outcomes.push(outcomes);
    }
    all_outcomes
}

/// Prints the exact share of each candidate with part of the training prices.
fn print_learning_curve(prices: &Prices) {
    println!("\nlearning curve, exact share with folds by route");
    for (candidate, name) in CANDIDATES {
        print!("{name:<16}");
        for training_percentage in TRAINING_PERCENTAGES {
            let outcomes = outcomes_of(candidate, prices, Folds::Route, training_percentage);
            print!(
                " {training_percentage:>4}%: {:<5}",
                percentage(share(&outcomes, |outcome| outcome.exact))
            );
        }
        println!();
    }
}

/// Prints for each operator the exact share of each candidate, its number of learned values and
/// the number of station pairs that it is expected to miss.
fn print_operators(
    prices: &Prices,
    outcomes_by_candidate: &[Vec<Outcome>],
    pair_counts: &BTreeMap<String, usize>,
) {
    let fares = &prices.fares;
    println!("\nper operator with folds by route: exact share, values, pairs left for a table");
    print!("{:<24} {:>7} {:>8}", "operator", "prices", "pairs");
    for (_, name) in CANDIDATES {
        print!(" {name:>22}");
    }
    println!();
    let everything: Vec<&FixedFare> = fares.iter().collect();
    let trained: Vec<TrainedCandidate<'_>> = CANDIDATES
        .iter()
        .map(|&(candidate, _)| TrainedCandidate::train(candidate, &everything, &prices.other))
        .collect();
    let operators: BTreeSet<&str> = fares.iter().map(FixedFare::operator).collect();
    for operator in operators {
        let own = fares.iter().filter(|fare| fare.operator() == operator);
        let price_count = own.clone().count();
        let categories: BTreeSet<&str> = own
            .map(|fare| fare.observation.run.rides[0].category.as_str())
            .collect();
        let pairs = pair_counts.get(operator).copied();
        print!(
            "{operator:<24} {price_count:>7} {:>8}",
            pairs.map_or_else(|| "-".to_owned(), |pairs| pairs.to_string())
        );
        for (outcomes, trained) in outcomes_by_candidate.iter().zip(&trained) {
            let exact = share(
                outcomes
                    .iter()
                    .filter(|outcome| fares[outcome.fare].operator() == operator),
                |outcome| outcome.exact,
            );
            // Counts are small enough for `f64`.
            #[expect(clippy::cast_precision_loss)]
            let table = pairs.map_or_else(
                || "-".to_owned(),
                |pairs| format!("{:.0}", (1.0 - exact) * pairs as f64),
            );
            let size = trained.size(operator, categories.len());
            print!(
                " {:>22}",
                format!("{} {size:>4} {table:>7}", percentage(exact))
            );
        }
        println!();
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let path = arguments.next().expect("pass the file with prices");
    let model = PriceModel::prior().expect("the price model loads");
    let pair_counts = arguments
        .next()
        .map(|path| read_pair_counts(&path, &model))
        .unwrap_or_default();
    let prices = read_prices(&path, &model);
    println!("{} fixed fares", prices.fares.len());
    let by_route = print_comparison(&prices, Folds::Route);
    print_comparison(&prices, Folds::Station);
    print_learning_curve(&prices);
    print_operators(&prices, &by_route, &pair_counts);
}
