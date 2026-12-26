//! The prices of night trains: the ticket without a pass and the accommodation with and without
//! a pass, fitted to the offers of booking sites and to published sleeper fares.
//!
//! The shop lists, for one night train, the price of every kind of accommodation. Without a
//! pass, the price holds the ticket and the accommodation together. A pass holder asks for the
//! same train with the Interrail card and pays the accommodation only, with the reservation. The
//! two are not a fixed difference apart, so each is fitted by itself.
//!
//! The Amtrak and VIA Rail sleepers are fitted to a few published fares, and only their
//! accommodation is priced.
//!
//! `docs/night-train-fares.md` describes the data and the fit.

use std::collections::HashMap;

use btt_model::{EuroCents, Price, PriceKind, PriceSource};
use chrono::{Datelike, NaiveDate};
use nalgebra::{DMatrix, DVector};
use serde::Deserialize;

use crate::FareDataError;
use crate::price_book::{RideFacts, TicketPriceSource};

/// The factor from the straight line between the end stations of a night train to the length of
/// its line. The planner measures rides along the line, and a night train runs about a third
/// longer than the straight line, such as 733 km for Amsterdam to Basel against 560 km.
const LINE_PER_STRAIGHT: f64 = 1.3;

/// The distance in kilometres at which the fitted level holds.
const REFERENCE_KILOMETRES: f64 = 600.0;

/// The categories of the timetable that stand for the night trains that the ÖBB shop sells, in
/// lower case.
const NIGHT_CATEGORIES: &[&str] = &["nj", "nightjet", "en", "euronight"];

/// The id in `operators.toml` of European Sleeper.
const EUROPEAN_SLEEPER: &str = "european-sleeper";

/// The id in `operators.toml` of Snälltåget.
const SNALLTAGET: &str = "snalltaget";

/// The id in `operators.toml` of Amtrak.
const AMTRAK: &str = "amtrak";

/// The id in `operators.toml` of VIA Rail.
const VIA_RAIL: &str = "via-rail";

/// The season of a VIA Rail fare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViaRailSeason {
    /// From November to April.
    Winter,
    /// From May to October.
    Summer,
}

/// An operator of night trains, whose prices are fitted to its own offers or published fares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NightOperator {
    /// The Nightjet and the EuroNight trains that the ÖBB shop sells.
    Oebb,
    /// The trains of European Sleeper.
    EuropeanSleeper,
    /// The night trains of Snälltåget.
    Snalltaget,
    /// The sleeper trains of Amtrak.
    Amtrak,
    /// The sleeper trains of VIA Rail in one of its seasons.
    ViaRail(ViaRailSeason),
}

impl NightOperator {
    /// Returns the European night operator of a train from its operator and category, or
    /// `None` for another train. The ÖBB shop sells the trains of its categories whoever runs
    /// them. `of_sleeper` returns the North American operators.
    pub fn of(operator: &str, category: &str) -> Option<Self> {
        if NIGHT_CATEGORIES.contains(&category.to_lowercase().as_str()) {
            Some(Self::Oebb)
        } else if operator == EUROPEAN_SLEEPER {
            Some(Self::EuropeanSleeper)
        } else if operator == SNALLTAGET {
            Some(Self::Snalltaget)
        } else {
            None
        }
    }

    /// Returns the North American operator of a sleeper train from the id of its operator and
    /// the day it departs, or `None` for another operator.
    pub fn of_sleeper(operator: &str, departure_date: NaiveDate) -> Option<Self> {
        match operator {
            AMTRAK => Some(Self::Amtrak),
            VIA_RAIL if (5..=10).contains(&departure_date.month()) => {
                Some(Self::ViaRail(ViaRailSeason::Summer))
            }
            VIA_RAIL => Some(Self::ViaRail(ViaRailSeason::Winter)),
            _ => None,
        }
    }

    /// Returns the two kinds of bed whose prices bound the accommodation of the operator.
    fn bed_kinds(self) -> (Accommodation, Accommodation) {
        match self {
            Self::Oebb | Self::EuropeanSleeper | Self::Snalltaget => {
                (Accommodation::Couchette, Accommodation::Berth)
            }
            Self::Amtrak | Self::ViaRail(_) => (Accommodation::Berth, Accommodation::Bedroom),
        }
    }

    /// Returns the name of the offers that the prices are fitted to, for the note of a price.
    fn offers_name(self) -> &'static str {
        match self {
            Self::Oebb => "ÖBB night train offers",
            Self::EuropeanSleeper => "European Sleeper offers",
            Self::Snalltaget => "Snälltåget offers",
            Self::Amtrak => "Published Amtrak sleeper fares",
            Self::ViaRail(_) => "Published VIA Rail sleeper fares",
        }
    }
}

/// The share of the prices that the range of an estimate holds, as a number of standard
/// deviations of the log price: 1.28 holds 80 percent.
const RANGE_STANDARD_DEVIATIONS: f64 = 1.28;

/// The smallest standard deviation of the log price that a fit reports, so a range never
/// collapses to a point.
const SMALLEST_SPREAD: f64 = 0.1;

/// A kind of accommodation on a night train.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Accommodation {
    /// A seat in a seating car.
    Seat,
    /// A berth in a couchette compartment of four or six.
    Couchette,
    /// A berth in a sleeper compartment of one to three, such as an Amtrak roomette or a VIA
    /// Rail upper berth.
    Berth,
    /// A larger private room, such as an Amtrak bedroom or a place in a VIA Rail cabin for two.
    Bedroom,
}

impl Accommodation {
    /// Returns the name of the kind in the files of offers.
    fn file_name(self) -> &'static str {
        match self {
            Self::Seat => "SEAT",
            Self::Couchette => "COUCHETTE",
            Self::Berth => "BERTH",
            Self::Bedroom => "BEDROOM",
        }
    }
}

/// What a price holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriceBasis {
    /// The lowest price without a pass, which holds the ticket and the accommodation.
    WithoutPass,
    /// The lowest price for a holder of an Interrail pass, which holds the accommodation and the
    /// reservation, and no ticket.
    WithPass,
    /// The lowest price without a pass, less the price of a seat of the same tariff on the same
    /// train.
    /// Added to the price of a ticket that holds a seat, it makes the price of the
    /// accommodation. A seat has none.
    ExtraOverSeat,
}

/// What one compartment of a train costs by tariff, as the file of offers lists it.
#[derive(Debug, Clone, Deserialize)]
struct Compartment {
    /// The kind of accommodation.
    #[serde(rename = "type")]
    kind: String,
    /// The price of each tariff without a pass.
    #[serde(default)]
    prices: HashMap<String, f64>,
    /// The price of each tariff for a holder of a pass.
    #[serde(default)]
    pass: HashMap<String, f64>,
}

/// A station of a night train.
#[derive(Debug, Clone, Deserialize)]
struct TrainStation {
    /// The name of the station.
    name: String,
}

/// One night train with its offers on a day, one line of `night_fares.jsonl`.
#[derive(Debug, Clone, Deserialize)]
struct NightTrainOffers {
    /// The first station.
    from: TrainStation,
    /// The last station.
    to: TrainStation,
    /// The day the offers were collected, as `YYYY-MM-DD`.
    collected_on: String,
    /// The train, such as `NJ 466`.
    train: String,
    /// The distance in a straight line between the end stations, in kilometres.
    straight_kilometres: f64,
    /// The euro that one unit of the currency of the prices is worth. A file without it holds
    /// prices in euro.
    #[serde(default)]
    euro_per_unit: Option<f64>,
    /// The compartments of the train.
    compartments: Vec<Compartment>,
}

impl NightTrainOffers {
    /// Converts the prices of the train to euro.
    fn convert_to_euro(mut self) -> Self {
        if let Some(rate) = self.euro_per_unit.take() {
            for compartment in &mut self.compartments {
                for price in compartment
                    .prices
                    .values_mut()
                    .chain(compartment.pass.values_mut())
                {
                    *price *= rate;
                }
            }
        }
        self
    }

    /// Returns the lowest price of an accommodation among the tariffs and the compartments.
    fn lowest(&self, accommodation: Accommodation, with_pass: bool) -> Option<f64> {
        let wanted = accommodation.file_name();
        self.compartments
            .iter()
            .filter(|compartment| compartment.kind == wanted)
            .flat_map(|compartment| {
                if with_pass {
                    compartment.pass.values()
                } else {
                    compartment.prices.values()
                }
            })
            .copied()
            .reduce(f64::min)
    }

    /// Returns the tariffs that the train sells without a pass.
    fn tariffs(&self) -> Vec<String> {
        let mut tariffs: Vec<String> = self
            .compartments
            .iter()
            .flat_map(|compartment| compartment.prices.keys().cloned())
            .collect();
        tariffs.sort_unstable();
        tariffs.dedup();
        tariffs
    }

    /// Returns the lowest price of an accommodation in a tariff without a pass.
    fn lowest_of_tariff(&self, accommodation: Accommodation, tariff: &str) -> Option<f64> {
        let wanted = accommodation.file_name();
        self.compartments
            .iter()
            .filter(|compartment| compartment.kind == wanted)
            .filter_map(|compartment| compartment.prices.get(tariff))
            .copied()
            .reduce(f64::min)
    }

    /// Returns the price of the measure of the train, or `None` when the train has none.
    fn price(&self, accommodation: Accommodation, basis: PriceBasis) -> Option<f64> {
        match basis {
            PriceBasis::WithoutPass => self.lowest(accommodation, false),
            PriceBasis::WithPass => self.lowest(accommodation, true),
            PriceBasis::ExtraOverSeat => {
                if accommodation == Accommodation::Seat {
                    return None;
                }
                // The extra is taken within one tariff, because a seat and a bed of different
                // tariffs differ by more than the bed.
                self.tariffs()
                    .into_iter()
                    .filter_map(|tariff| {
                        let bed = self.lowest_of_tariff(accommodation, &tariff)?;
                        let seat = self.lowest_of_tariff(Accommodation::Seat, &tariff)?;
                        (bed > seat).then_some(bed - seat)
                    })
                    .reduce(f64::min)
            }
        }
    }
}

/// A ridge regression of the log price on the log distance and the kind of train.
#[derive(Debug, Clone)]
struct Fit {
    /// The weights: the log price at the reference distance, the slope on the log distance and
    /// the offset of a EuroNight.
    weights: [f64; 3],
    /// The standard deviation of the log price around the fit.
    spread: f64,
    /// The number of trains the fit uses.
    count: usize,
}

/// The ridge penalty on the slope and the offset of a EuroNight.
const RIDGE: f64 = 1.0;

impl Fit {
    /// Returns the features of a train.
    fn features(kilometres: f64, euronight: bool) -> [f64; 3] {
        [
            1.0,
            (kilometres / REFERENCE_KILOMETRES).ln(),
            f64::from(u8::from(euronight)),
        ]
    }

    /// Fits observations of a log price, or returns `None` with fewer than five.
    fn new(observations: &[([f64; 3], f64)]) -> Option<Self> {
        if observations.len() < 5 {
            return None;
        }
        let mut gram = DMatrix::<f64>::zeros(3, 3);
        let mut moment = DVector::<f64>::zeros(3);
        for (features, log_price) in observations {
            let x = DVector::from_row_slice(features);
            gram += &x * x.transpose();
            moment += &x * *log_price;
        }
        // The level is not penalized, the slope and the offset are.
        gram[(1, 1)] += RIDGE;
        gram[(2, 2)] += RIDGE;
        let solved = gram.lu().solve(&moment)?;
        let weights = [solved[0], solved[1], solved[2]];
        let squares: f64 = observations
            .iter()
            .map(|(features, log_price)| {
                let predicted: f64 = features.iter().zip(&weights).map(|(x, w)| x * w).sum();
                (log_price - predicted).powi(2)
            })
            .sum();
        // Counts are small enough for `f64`.
        #[expect(clippy::cast_precision_loss)]
        let degrees = (observations.len() as f64 - 3.0).max(1.0);
        Some(Self {
            weights,
            spread: (squares / degrees).sqrt().max(SMALLEST_SPREAD),
            count: observations.len(),
        })
    }

    /// Returns the median, the low and the high end of a range, in euro.
    fn range(&self, kilometres: f64, euronight: bool) -> (f64, f64, f64) {
        let features = Self::features(kilometres, euronight);
        let log_price: f64 = features.iter().zip(&self.weights).map(|(x, w)| x * w).sum();
        let half_width = RANGE_STANDARD_DEVIATIONS * self.spread;
        (
            log_price.exp(),
            (log_price - half_width).exp(),
            (log_price + half_width).exp(),
        )
    }
}

/// An estimate of a price, in euro.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NightEstimate {
    /// The median of the price.
    pub median: f64,
    /// The low end of the range that holds four of five prices.
    pub low: f64,
    /// The high end of that range.
    pub high: f64,
    /// The number of trains the estimate is fitted to.
    pub trains: usize,
}

/// How well a measure is predicted on trains the fit has not seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasureScore {
    /// The accommodation.
    pub accommodation: Accommodation,
    /// What the price holds.
    pub basis: PriceBasis,
    /// The number of trains scored.
    pub count: usize,
    /// The median error as a factor, such as 1.2 for 20 percent off.
    pub median_error: f64,
    /// The median error of a price that ignores the distance and the kind of train, which is the
    /// median of the other trains.
    pub baseline_median_error: f64,
    /// The share of the prices inside the range of their estimate.
    pub inside_share: f64,
}

/// The measures that the fit covers.
const MEASURES: [(Accommodation, PriceBasis); 12] = [
    (Accommodation::Seat, PriceBasis::WithoutPass),
    (Accommodation::Seat, PriceBasis::WithPass),
    (Accommodation::Seat, PriceBasis::ExtraOverSeat),
    (Accommodation::Couchette, PriceBasis::WithoutPass),
    (Accommodation::Couchette, PriceBasis::WithPass),
    (Accommodation::Couchette, PriceBasis::ExtraOverSeat),
    (Accommodation::Berth, PriceBasis::WithoutPass),
    (Accommodation::Berth, PriceBasis::WithPass),
    (Accommodation::Berth, PriceBasis::ExtraOverSeat),
    (Accommodation::Bedroom, PriceBasis::WithoutPass),
    (Accommodation::Bedroom, PriceBasis::WithPass),
    (Accommodation::Bedroom, PriceBasis::ExtraOverSeat),
];

/// Reads the trains from the text of `night_fares.jsonl`.
fn parse_trains(text: &str) -> Result<Vec<NightTrainOffers>, FareDataError> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .map(NightTrainOffers::convert_to_euro)
                .map_err(|error| FareDataError::InvalidValue {
                    file: "night_fares.jsonl",
                    message: error.to_string(),
                })
        })
        .collect()
}

/// Returns the features and the log price of a measure for every train that has one.
fn observations(
    trains: &[NightTrainOffers],
    accommodation: Accommodation,
    basis: PriceBasis,
) -> Vec<([f64; 3], f64)> {
    trains
        .iter()
        .filter_map(|train| {
            let price = train.price(accommodation, basis)?;
            let features = Fit::features(
                train.straight_kilometres * LINE_PER_STRAIGHT,
                train.train.starts_with("EN"),
            );
            (price > 0.0).then(|| (features, price.ln()))
        })
        .collect()
}

/// Returns the fold of a train, by its two stations without regard to their order.
fn fold_of(train: &NightTrainOffers, folds: usize) -> usize {
    let mut stations = [train.from.name.as_str(), train.to.name.as_str()];
    stations.sort_unstable();
    let hash = stations
        .iter()
        .flat_map(|name| name.bytes())
        .fold(0_u64, |hash, byte| {
            hash.wrapping_mul(31).wrapping_add(u64::from(byte))
        });
    // The remainder is below `folds`, so it fits in `usize`.
    usize::try_from(hash % folds as u64).unwrap_or(0)
}

/// Returns the median of some numbers, which it sorts.
fn median_of(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The prices of night trains, fitted to the offers or the published fares of each operator.
#[derive(Debug, Clone)]
pub struct NightFares {
    /// The fit of each measure of each operator.
    fits: HashMap<(NightOperator, Accommodation, PriceBasis), Fit>,
    /// The day of the first and the last offers of each operator, for the note of a price.
    observed: HashMap<NightOperator, String>,
}

impl NightFares {
    /// Reads the offers of the ÖBB shop from the text of `night_fares.jsonl` and fits every
    /// measure.
    ///
    /// # Errors
    ///
    /// Returns an error for a line that is not a night train.
    pub fn from_jsonl(text: &str) -> Result<Self, FareDataError> {
        Self::from_sources(&[(NightOperator::Oebb, text)])
    }

    /// Reads the offers of each operator from the text of its file of offers and fits every
    /// measure of the operator.
    ///
    /// # Errors
    ///
    /// Returns an error for a line that is not a night train.
    pub fn from_sources(sources: &[(NightOperator, &str)]) -> Result<Self, FareDataError> {
        let mut fits = HashMap::new();
        let mut observed = HashMap::new();
        for &(operator, text) in sources {
            let trains = parse_trains(text)?;
            let mut days: Vec<&str> = trains
                .iter()
                .map(|train| train.collected_on.as_str())
                .collect();
            days.sort_unstable();
            let range = match (days.first(), days.last()) {
                (Some(first), Some(last)) if first != last => format!("{first} to {last}"),
                (Some(day), _) => (*day).to_owned(),
                _ => String::new(),
            };
            observed.insert(operator, range);
            for (accommodation, basis) in MEASURES {
                if let Some(fit) = Fit::new(&observations(&trains, accommodation, basis)) {
                    fits.insert((operator, accommodation, basis), fit);
                }
            }
        }
        Ok(Self { fits, observed })
    }

    /// Scores the fit of every measure on trains it was not fitted to. The trains are split into
    /// folds by their stations, so the two directions of a route and its other days are in the
    /// same fold, and each fold is predicted from the others.
    ///
    /// # Errors
    ///
    /// Returns an error for a line that is not a night train.
    pub fn cross_validate(text: &str, folds: usize) -> Result<Vec<MeasureScore>, FareDataError> {
        let trains = parse_trains(text)?;
        let mut scores = Vec::new();
        for (accommodation, basis) in MEASURES {
            let mut errors: Vec<f64> = Vec::new();
            let mut baseline_errors: Vec<f64> = Vec::new();
            let mut inside = 0_usize;
            for fold in 0..folds {
                let (testing, training): (Vec<&NightTrainOffers>, Vec<&NightTrainOffers>) = trains
                    .iter()
                    .partition(|train| fold_of(train, folds) == fold);
                let training: Vec<NightTrainOffers> = training.into_iter().cloned().collect();
                let observations = observations(&training, accommodation, basis);
                let Some(fit) = Fit::new(&observations) else {
                    continue;
                };
                let mut logs: Vec<f64> = observations.iter().map(|(_, log)| *log).collect();
                let baseline = median_of(&mut logs);
                for train in testing {
                    let Some(price) = train.price(accommodation, basis) else {
                        continue;
                    };
                    let (median, low, high) = fit.range(
                        train.straight_kilometres * LINE_PER_STRAIGHT,
                        train.train.starts_with("EN"),
                    );
                    errors.push((price.ln() - median.ln()).abs());
                    baseline_errors.push((price.ln() - baseline).abs());
                    inside += usize::from(price >= low && price <= high);
                }
            }
            if errors.is_empty() {
                continue;
            }
            // Counts are small enough for `f64`.
            #[expect(clippy::cast_precision_loss)]
            let inside_share = inside as f64 / errors.len() as f64;
            scores.push(MeasureScore {
                accommodation,
                basis,
                count: errors.len(),
                median_error: median_of(&mut errors).exp(),
                baseline_median_error: median_of(&mut baseline_errors).exp(),
                inside_share,
            });
        }
        Ok(scores)
    }

    /// Returns the estimate of a measure for a night train of an operator and a length in
    /// kilometres along its line, or `None` when the offers of the operator hold none.
    pub fn estimate(
        &self,
        operator: NightOperator,
        accommodation: Accommodation,
        basis: PriceBasis,
        kilometres: f64,
        euronight: bool,
    ) -> Option<NightEstimate> {
        let fit = self.fits.get(&(operator, accommodation, basis))?;
        let (median, low, high) = fit.range(kilometres.max(1.0), euronight);
        Some(NightEstimate {
            median,
            low,
            high,
            trains: fit.count,
        })
    }

    /// Returns whether a category of the timetable is a night train that the ÖBB shop sells.
    pub fn sells(category: &str) -> bool {
        NIGHT_CATEGORIES.contains(&category.to_lowercase().as_str())
    }

    /// Returns the estimated price in euro of the cheapest seat without a pass on a night train of
    /// an operator and a category over a distance, or `None` when the offers hold too few trains
    /// for the fit.
    pub fn seat_price(
        &self,
        operator: NightOperator,
        category: &str,
        kilometres: f64,
    ) -> Option<f64> {
        self.estimate(
            operator,
            Accommodation::Seat,
            PriceBasis::WithoutPass,
            kilometres,
            Self::is_euronight(category),
        )
        .map(|estimate| estimate.median)
    }

    /// Returns whether a category is a EuroNight.
    pub fn is_euronight(category: &str) -> bool {
        matches!(category.to_lowercase().as_str(), "en" | "euronight")
    }

    /// Returns the price of the accommodation of a night ride as a range between the two kinds
    /// of bed of the operator, or `None` when the offers hold no such price.
    ///
    /// A pass holder pays the accommodation with the reservation. Without a pass, the ticket
    /// holds a seat, so the accommodation is the extra over the seat.
    pub fn accommodation_price(
        &self,
        operator: NightOperator,
        category: &str,
        kilometres: f64,
        with_pass: bool,
    ) -> Option<Price> {
        let basis = if with_pass {
            PriceBasis::WithPass
        } else {
            PriceBasis::ExtraOverSeat
        };
        let euronight = Self::is_euronight(category);
        let (first_kind, second_kind) = operator.bed_kinds();
        let first = self.estimate(operator, first_kind, basis, kilometres, euronight)?;
        let second = self.estimate(operator, second_kind, basis, kilometres, euronight)?;
        let (low, high) = (
            first.median.min(second.median),
            first.median.max(second.median),
        );
        Some(Price {
            low: EuroCents::from_euro(low),
            high: EuroCents::from_euro(high),
            kind: PriceKind::Range,
            source: PriceSource {
                name: operator.offers_name().into(),
                note: self
                    .accommodation_note(operator, with_pass, first.trains.min(second.trains))
                    .into(),
                as_of: None,
                page: None,
            },
            original: None,
        })
    }

    /// Returns the note of an accommodation price of an operator, fitted to `trains` offers.
    fn accommodation_note(
        &self,
        operator: NightOperator,
        with_pass: bool,
        trains: usize,
    ) -> String {
        let days = self.observed.get(&operator).map_or("", String::as_str);
        let beds = match operator {
            NightOperator::Oebb | NightOperator::EuropeanSleeper | NightOperator::Snalltaget => {
                let holds = if with_pass {
                    "the accommodation with its reservation, which a pass holder pays instead of a \
                     ticket"
                } else {
                    "the accommodation on top of the ticket, which holds a seat"
                };
                return format!(
                    "The price of {holds}, from the lowest couchette to the lowest berth, as \
                     fitted to {trains} of the offers of the booking site for night trains of the \
                     days {days}. Night train prices follow demand, so a price can lie well \
                     outside the range."
                );
            }
            NightOperator::Amtrak => {
                "from a roomette to a bedroom. A room is for up to two travellers, and a traveller \
                 alone pays the whole room"
            }
            NightOperator::ViaRail(_) => "from an upper berth to a place in a cabin for two",
        };
        format!(
            "The price of a bed on top of the ticket, which holds a seat, {beds}. It is fitted to \
             {trains} published fares that were read on {days}. Sleeper prices follow demand, so a \
             price can lie well outside the range."
        )
    }
}

/// Prices the runs of night trains from the offers of the booking sites.
#[derive(Debug, Clone)]
pub struct NightTrainTickets(pub NightFares);

impl TicketPriceSource for NightTrainTickets {
    fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price> {
        let (night, operator) = run
            .iter()
            .filter(|ride| ride.offers_berths)
            .filter_map(|ride| Some((ride, NightOperator::of(ride.operator, ride.category)?)))
            .max_by(|a, b| a.0.distance_kilometres.total_cmp(&b.0.distance_kilometres))?;
        // A run that holds a night train and a short feeder, such as a train to the station, is
        // priced as the night train, which sets the price. A run with a long other train is not.
        let longest = run
            .iter()
            .map(|ride| ride.distance_kilometres)
            .fold(0.0, f64::max);
        if night.distance_kilometres < longest {
            return None;
        }
        let kilometres: f64 = run.iter().map(|ride| ride.distance_kilometres).sum();
        let estimate = self.0.estimate(
            operator,
            Accommodation::Seat,
            PriceBasis::WithoutPass,
            kilometres,
            NightFares::is_euronight(night.category),
        )?;
        let (mut low, mut high) = (
            EuroCents::from_euro(estimate.low),
            EuroCents::from_euro(estimate.high),
        );
        // European Sleeper sells a ticket with its place, so the ticket of a night ride holds the
        // bed and the ride has no accommodation to pay on top. See `NightFares::accommodation_price`.
        let mut holds = "a seat";
        if operator == NightOperator::EuropeanSleeper
            && let Some(bed) = self.0.accommodation_price(
                operator,
                night.category,
                night.distance_kilometres,
                false,
            )
        {
            low = EuroCents(low.0.saturating_add(bed.low.0));
            high = EuroCents(high.0.saturating_add(bed.high.0));
            holds = "a bed, from the lowest couchette to the lowest berth";
        }
        Some(Price {
            low,
            high,
            kind: PriceKind::Range,
            source: PriceSource {
                name: operator.offers_name().into(),
                note: format!(
                    "The lowest ticket for a night train, which holds {holds}, as fitted to {} \
                     offers of the booking site for night trains of the days {}. The price \
                     hardly depends on the distance and follows demand.",
                    estimate.trains,
                    self.0.observed.get(&operator).map_or("", String::as_str),
                )
                .into(),
                as_of: None,
                page: None,
            },
            original: None,
        })
    }
}

#[cfg(test)]
mod tests;
