//! The published fares of North American commuter railways, and the price source that uses them.
//!
//! The railways publish a fare for every pair of fare zones in their timetable feeds. The
//! `commuter_fares` example of `btt-builder` extracts those fares into
//! `data/fares/commuter_fares.jsonl`, with one line for each operator. The fares are one-way
//! adult fares, so this module knows nothing about passes, round trips or discounts.

use btt_model::{EuroCents, ForeignAmount, GeoCoordinates, Price, PriceKind, PriceSource};
use chrono::{Datelike, NaiveDate, Weekday};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use smol_str::SmolStr;

use crate::{ExchangeRates, FareDataError, RideFacts, TicketPriceSource};

/// The largest distance in metres between a station of a plan and a station of a fare table for
/// them to be the same place.
const MATCH_DISTANCE_METERS: f64 = 500.0;

/// The name of the data file, for error messages.
const FILE: &str = "commuter_fares.jsonl";

/// Fares in hundredths of a currency, from the zone of the row to the zone of the column. A
/// pair without a published fare is `None`.
type ZoneFares = Vec<Vec<Option<u32>>>;

/// A station of a fare table.
#[derive(Debug, Clone, Deserialize)]
struct FareStation {
    /// Latitude in degrees.
    latitude: f64,
    /// Longitude in degrees.
    longitude: f64,
    /// Index of the fare zone in the rows and columns of the fare tables.
    zone: usize,
}

/// One line of the data file.
#[derive(Debug, Clone, Deserialize)]
struct OperatorFaresLine {
    /// The operator as `data/operators.toml` names it.
    operator: SmolStr,
    /// ISO code of the currency of the fares.
    currency: SmolStr,
    /// Name of the source of the fares.
    source: SmolStr,
    /// The page of the operator that states its fares.
    page: SmolStr,
    /// The first day of the feed that the fares come from, if the feed states it.
    as_of: Option<NaiveDate>,
    /// Whether one ticket is valid on a journey with a change of train.
    allows_changes: bool,
    /// The stations that have a fare.
    stations: Vec<FareStation>,
    /// The fares on working days, and on every day without `weekend_fares`.
    fares: ZoneFares,
    /// The fares on Saturdays and Sundays, when they differ.
    #[serde(default)]
    weekend_fares: Option<ZoneFares>,
    /// Pairs of a distance in kilometres and a usual fare for it, with increasing distances.
    typical_fares: Vec<(u32, u32)>,
}

/// The fares of one operator.
#[derive(Debug, Clone)]
struct OperatorFares {
    /// The line of the data file.
    line: OperatorFaresLine,
    /// Euro for one unit of the currency of the fares.
    euro_per_unit: f64,
}

/// A fare in hundredths of the currency of an operator, from the lowest to the highest value
/// that it can have. The ends differ when the day of travel is not known and weekends have
/// their own fares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LocalFare {
    /// The lowest value.
    low: u32,
    /// The highest value.
    high: u32,
}

impl OperatorFares {
    /// Returns the zone of the station of the operator that is nearest to a position and
    /// within 500 m of it.
    fn zone_near(&self, coordinates: GeoCoordinates) -> Option<usize> {
        self.line
            .stations
            .iter()
            .filter_map(|station| {
                let position =
                    GeoCoordinates::from_degrees(station.latitude, station.longitude).ok()?;
                let distance = position.haversine_distance_meters(coordinates);
                (distance <= MATCH_DISTANCE_METERS).then_some((station.zone, distance))
            })
            .min_by(|first, second| first.1.total_cmp(&second.1))
            .map(|(zone, _)| zone)
    }

    /// Returns the published fare between two positions on a day, or `None` when a position is
    /// not a station of the operator or the pair of stations has no fare.
    fn fare(
        &self,
        from: GeoCoordinates,
        to: GeoCoordinates,
        date: Option<NaiveDate>,
    ) -> Option<LocalFare> {
        let (from_zone, to_zone) = (self.zone_near(from)?, self.zone_near(to)?);
        let weekday_fare = *self.line.fares.get(from_zone)?.get(to_zone)?;
        let weekend_fare = match &self.line.weekend_fares {
            Some(fares) => *fares.get(from_zone)?.get(to_zone)?,
            None => weekday_fare,
        };
        let (first, second) = match date.map(|date| date.weekday()) {
            Some(Weekday::Sat | Weekday::Sun) => (weekend_fare?, weekend_fare?),
            Some(_) => (weekday_fare?, weekday_fare?),
            None => (weekday_fare?, weekend_fare?),
        };
        Some(LocalFare {
            low: first.min(second),
            high: first.max(second),
        })
    }

    /// Returns the price of a run of rides of this operator: the fare from the first station to
    /// the last one when one ticket covers the run, else the sum of the fares of the rides.
    fn price(&self, run: &[RideFacts<'_>]) -> Option<Price> {
        let (first, last) = (run.first()?, run.last()?);
        let through = if run.len() == 1 || self.line.allows_changes {
            self.fare(first.from_coordinates?, last.to_coordinates?, first.date)
        } else {
            None
        };
        if let Some(fare) = through {
            return Some(self.to_price(fare, "Published one-way adult fare."));
        }
        let mut sum = LocalFare { low: 0, high: 0 };
        for ride in run {
            let fare = self.fare(ride.from_coordinates?, ride.to_coordinates?, ride.date)?;
            sum.low += fare.low;
            sum.high += fare.high;
        }
        let note = "Sum of the published one-way adult fares of the trains.";
        Some(self.to_price(sum, note))
    }

    /// Converts a fare to a price in euro. The price keeps the fare in its own currency.
    fn to_price(&self, fare: LocalFare, note: &str) -> Price {
        let euro = |hundredths: u32| {
            EuroCents::from_euro(f64::from(hundredths) / 100.0 * self.euro_per_unit)
        };
        let is_range = fare.low != fare.high;
        let note = if is_range {
            format!("{note} The fare is lower on weekends.").into()
        } else {
            note.into()
        };
        Price {
            low: euro(fare.low),
            high: euro(fare.high),
            kind: if is_range {
                PriceKind::Range
            } else {
                PriceKind::Formula
            },
            source: PriceSource {
                name: self.line.source.clone(),
                note,
                as_of: self.line.as_of,
                page: Some(self.line.page.clone()),
            },
            original: Some(ForeignAmount {
                hundredths: fare.low.midpoint(fare.high),
                currency: self.line.currency.clone(),
            }),
        }
    }
}

/// The published fares of every commuter railway that publishes them.
#[derive(Debug, Clone, Default)]
pub struct CommuterFares {
    /// The fares of each operator, by the name of the operator.
    operators: FxHashMap<SmolStr, OperatorFares>,
}

impl CommuterFares {
    /// Reads the fares from the text of the data file.
    ///
    /// # Errors
    ///
    /// Returns an error for a line that does not parse, for a currency without an exchange rate
    /// and for a station whose zone has no row or column in a fare table.
    pub(crate) fn from_jsonl(text: &str, rates: &ExchangeRates) -> Result<Self, FareDataError> {
        let invalid = |message: String| FareDataError::InvalidValue {
            file: FILE,
            message,
        };
        let mut operators = FxHashMap::default();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let line: OperatorFaresLine = serde_json::from_str(line)
                .map_err(|error| invalid(format!("A line does not parse: {error}.")))?;
            let euro_per_unit = rates
                .euro_per(&line.currency)
                .ok_or_else(|| invalid(format!("The currency {} has no rate.", line.currency)))?;
            let zones = line.fares.len();
            let tables = std::iter::once(&line.fares).chain(&line.weekend_fares);
            let square = tables
                .into_iter()
                .all(|table| table.len() == zones && table.iter().all(|row| row.len() == zones));
            if !square || line.stations.iter().any(|station| station.zone >= zones) {
                return Err(invalid(format!(
                    "The zones of {} do not match its fare tables.",
                    line.operator
                )));
            }
            operators.insert(
                line.operator.clone(),
                OperatorFares {
                    line,
                    euro_per_unit,
                },
            );
        }
        Ok(Self { operators })
    }

    /// Returns whether an operator has published fares and requires a ticket for each train.
    pub fn requires_ticket_per_train(&self, operator: &str) -> bool {
        self.operators
            .get(operator)
            .is_some_and(|fares| !fares.line.allows_changes)
    }

    /// Returns a usual fare in euro of an operator for a distance in kilometres, or `None` for
    /// an operator without published fares. The fare is interpolated between the two nearest
    /// distances of the table, and it is constant beyond the ends of the table.
    pub fn typical_price_euro(&self, operator: &str, kilometres: f64) -> Option<f64> {
        let fares = self.operators.get(operator)?;
        let points = &fares.line.typical_fares;
        let above = points.partition_point(|&(distance, _)| f64::from(distance) < kilometres);
        let hundredths = match (
            above.checked_sub(1).and_then(|below| points.get(below)),
            points.get(above),
        ) {
            (Some(&(low_distance, low_fare)), Some(&(high_distance, high_fare))) => {
                let share = (kilometres - f64::from(low_distance))
                    / f64::from(high_distance - low_distance);
                f64::from(low_fare) + share * (f64::from(high_fare) - f64::from(low_fare))
            }
            (Some(&(_, fare)), None) | (None, Some(&(_, fare))) => f64::from(fare),
            (None, None) => return None,
        };
        Some(hundredths / 100.0 * fares.euro_per_unit)
    }
}

impl TicketPriceSource for CommuterFares {
    fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price> {
        let operator = run.first()?.operator;
        if run.iter().any(|ride| ride.operator != operator) {
            return None;
        }
        self.operators.get(operator)?.price(run)
    }
}

#[cfg(test)]
mod tests;
