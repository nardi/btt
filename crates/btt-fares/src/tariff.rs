//! Operator tariffs that are a function of the distance, and booking windows.

use btt_model::{EuroCents, ForeignAmount, Price, PriceKind, PriceSource};
use chrono::NaiveDate;
use serde::Deserialize;
use smol_str::SmolStr;

use crate::FareDataError;
use crate::price_book::{RideFacts, TicketPriceSource};

/// A tariff of the form `base + per_kilometre * distance` in the operator's currency.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DistanceTariff {
    /// Identifies the tariff.
    pub id: SmolStr,
    /// Name of the operator.
    pub operator: SmolStr,
    /// The country whose domestic rides the tariff prices.
    pub country: SmolStr,
    /// Where the numbers come from.
    pub source: SmolStr,
    /// The day the tariff was valid.
    pub as_of: NaiveDate,
    /// What the tariff is, and how well the formula fits it.
    pub notes: SmolStr,
    /// Fixed part of the price in the operator's currency.
    base: f64,
    /// Price per kilometre in the operator's currency.
    per_kilometre: f64,
    /// Euro for one unit of the operator's currency.
    euro_per_crown: f64,
}

impl DistanceTariff {
    /// Returns the price in euro of a ticket for a distance in kilometres.
    pub fn price_euro(&self, kilometres: f64) -> f64 {
        self.price_crowns(kilometres) * self.euro_per_crown
    }

    /// Returns the price in crowns of a ticket for a distance in kilometres.
    pub fn price_crowns(&self, kilometres: f64) -> f64 {
        self.base + self.per_kilometre * kilometres
    }
}

impl TicketPriceSource for DistanceTariff {
    fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price> {
        let domestic = run.iter().all(|ride| {
            ride.from_country == Some(self.country.as_str())
                && ride.to_country == Some(self.country.as_str())
        });
        if !domestic || run.is_empty() {
            return None;
        }
        let kilometres: f64 = run.iter().map(|ride| ride.distance_kilometres).sum();
        let cents = EuroCents::from_euro(self.price_euro(kilometres));
        Some(Price {
            low: cents,
            high: cents,
            kind: PriceKind::Formula,
            source: PriceSource {
                name: format!("{} basic fare", self.operator).into(),
                note: format!(
                    "{} The distance is the length of the line, and the tariff distance can be a \
                     little longer. Cheaper offers may exist.",
                    self.notes
                )
                .into(),
                as_of: Some(self.as_of),
                page: Some(self.source.clone()),
            },
            original: Some(ForeignAmount {
                // Prices in crowns are whole numbers well inside the range of `u32` hundredths.
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                hundredths: (self.price_crowns(kilometres).round() * 100.0) as u32,
                currency: "CZK".into(),
            }),
        })
    }
}

/// A tariff whose price is a function of the length of a run, in the operator's currency.
///
/// The price model uses the price for the length of the track as the estimate. An operator sets
/// the tariff distance itself, and it can differ from that length. The price can then be wrong.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LengthTariff {
    /// Identifies the tariff.
    pub id: SmolStr,
    /// The operators that sell fares of the tariff.
    pub operators: Vec<SmolStr>,
    /// The country whose domestic rides the tariff prices.
    pub country: SmolStr,
    /// The categories of trains that the tariff prices. An empty list stands for every
    /// category of the fixed pricing class.
    #[serde(default)]
    pub categories: Vec<SmolStr>,
    /// Where the numbers come from.
    pub source: SmolStr,
    /// The first day that the prices are valid.
    pub as_of: NaiveDate,
    /// What the tariff is.
    pub notes: SmolStr,
    /// The ISO code of the currency of the prices.
    pub currency: SmolStr,
    /// The length of a run that the tariff uses.
    length: TariffLength,
    /// The prices for the length.
    #[serde(flatten)]
    prices: LengthPrices,
    /// Euro for one unit of `currency`, from the exchange rates of the same file.
    #[serde(skip)]
    euro_per_unit: f64,
}

/// The length of a run that a `LengthTariff` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum TariffLength {
    /// The length of the shortest route over the tracks. The tariff does not cover a run with a
    /// ride whose track length is unknown.
    ShortestTrack,
    /// The length of the track along the stops of the train, or the length of the line for a ride
    /// whose track length is unknown.
    TrackAlongStopsOrLine,
}

/// How the price of a `LengthTariff` depends on the length.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LengthPrices {
    /// One price for each band of distances, in order of distance.
    Bands(Vec<DistanceBand>),
    /// Points of a curve with straight lines between them, in order of distance. The price is
    /// rounded to a multiple of `CURVE_PRICE_STEP`.
    Curve(Vec<CurvePoint>),
}

/// The step of the prices from a curve, in the currency of the tariff.
const CURVE_PRICE_STEP: f64 = 0.1;

/// One point of the curve of a `LengthTariff`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
struct CurvePoint {
    /// The distance, in kilometres.
    kilometres: f64,
    /// The price of a ticket for the distance.
    price: f64,
}

/// One band of a `LengthTariff`.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
struct DistanceBand {
    /// The longest distance of the band, in kilometres.
    up_to_kilometres: f64,
    /// The price of a ticket for a distance in the band.
    price: f64,
}

impl LengthTariff {
    /// Returns the price in the currency of the tariff for a distance in kilometres. A tariff
    /// with bands uses the distance in whole kilometres. A distance beyond the last band or the
    /// last point of the curve gets the price of that band or point.
    pub fn local_price(&self, kilometres: f64) -> f64 {
        match &self.prices {
            LengthPrices::Bands(bands) => bands
                .iter()
                .find(|band| kilometres.round() <= band.up_to_kilometres)
                .or(bands.last())
                .map_or(0.0, |band| band.price),
            LengthPrices::Curve(points) => {
                let price = curve_price(points, kilometres);
                (price / CURVE_PRICE_STEP).round() * CURVE_PRICE_STEP
            }
        }
    }

    /// Returns the price in euro for a distance in kilometres.
    pub fn price_euro(&self, kilometres: f64) -> f64 {
        self.local_price(kilometres) * self.euro_per_unit
    }

    /// Returns the distance of a run in kilometres that sets its price, or `None` when the
    /// tariff does not cover the run or needs a track length that is unknown.
    pub(crate) fn tariff_kilometres(&self, run: &[RideFacts<'_>]) -> Option<f64> {
        if !self.covers(run) {
            return None;
        }
        run.iter()
            .map(|ride| match self.length {
                TariffLength::ShortestTrack => ride
                    .track_length
                    .map(|length| f64::from(length.shortest_metres) / 1000.0),
                TariffLength::TrackAlongStopsOrLine => Some(
                    ride.track_length
                        .map_or(ride.distance_kilometres, |length| {
                            f64::from(length.along_stops_metres) / 1000.0
                        }),
                ),
            })
            .sum()
    }

    /// Returns whether the operators of the tariff run every ride of a run inside its country in
    /// one of its categories.
    fn covers(&self, run: &[RideFacts<'_>]) -> bool {
        !run.is_empty()
            && run.iter().all(|ride| {
                self.operators
                    .iter()
                    .any(|operator| operator == ride.operator)
                    && ride.from_country == Some(self.country.as_str())
                    && ride.to_country == Some(self.country.as_str())
                    && (self.categories.is_empty()
                        || self
                            .categories
                            .iter()
                            .any(|category| category.eq_ignore_ascii_case(ride.category)))
            })
    }
}

/// Returns the price of a distance on the straight lines between the points of a curve.
fn curve_price(points: &[CurvePoint], kilometres: f64) -> f64 {
    let next = points.partition_point(|point| point.kilometres < kilometres);
    match (
        next.checked_sub(1).and_then(|last| points.get(last)),
        points.get(next),
    ) {
        (Some(last), Some(next)) => {
            let share = (kilometres - last.kilometres) / (next.kilometres - last.kilometres);
            last.price + share * (next.price - last.price)
        }
        (Some(point), None) | (None, Some(point)) => point.price,
        (None, None) => 0.0,
    }
}

/// How far ahead tickets of a country can be bought.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct BookingWindow {
    /// The country of the first train.
    pub country: SmolStr,
    /// Days before the departure that sales open.
    pub days: u32,
    /// Name of the operator the window is for.
    pub operator: SmolStr,
    /// Where the number comes from.
    pub source: SmolStr,
    /// What to know about the window.
    pub notes: SmolStr,
}

/// The `[[tariff]]` list of `tariffs.toml`.
#[derive(Deserialize)]
struct TariffsFile {
    /// The tariffs.
    tariff: Vec<DistanceTariff>,
}

/// The `[[length_tariff]]` list of `tariffs.toml`.
#[derive(Deserialize)]
struct LengthTariffsFile {
    /// The tariffs.
    #[serde(default)]
    length_tariff: Vec<LengthTariff>,
}

/// The `[[window]]` list of `booking_windows.toml`.
#[derive(Deserialize)]
struct WindowsFile {
    /// The windows.
    window: Vec<BookingWindow>,
}

/// Reads the tariffs from the text of `tariffs.toml`.
pub(crate) fn tariffs_from_toml(text: &str) -> Result<Vec<DistanceTariff>, FareDataError> {
    let file: TariffsFile = toml::from_str(text).map_err(|source| FareDataError::Invalid {
        file: "tariffs.toml",
        source,
    })?;
    Ok(file.tariff)
}

/// Reads the length tariffs from the text of `tariffs.toml`, with the rate to euro of each one.
pub(crate) fn length_tariffs_from_toml(text: &str) -> Result<Vec<LengthTariff>, FareDataError> {
    let file: LengthTariffsFile =
        toml::from_str(text).map_err(|source| FareDataError::Invalid {
            file: "tariffs.toml",
            source,
        })?;
    let rates = exchange_rates(text)?;
    file.length_tariff
        .into_iter()
        .map(|mut tariff| {
            let Some(rate) = rates.euro_per(&tariff.currency) else {
                return Err(FareDataError::InvalidValue {
                    file: "tariffs.toml",
                    message: format!(
                        "The length tariff {} has the unknown currency {}.",
                        tariff.id, tariff.currency
                    ),
                });
            };
            let distances: Vec<f64> = match &tariff.prices {
                LengthPrices::Bands(bands) => {
                    bands.iter().map(|band| band.up_to_kilometres).collect()
                }
                LengthPrices::Curve(points) => {
                    points.iter().map(|point| point.kilometres).collect()
                }
            };
            let ordered = distances.windows(2).all(|pair| pair[0] < pair[1]);
            if distances.is_empty() || !ordered {
                return Err(FareDataError::InvalidValue {
                    file: "tariffs.toml",
                    message: format!(
                        "The prices of the length tariff {} are empty or not in order of distance.",
                        tariff.id
                    ),
                });
            }
            tariff.euro_per_unit = rate;
            Ok(tariff)
        })
        .collect()
}

/// The `[exchange_rates]` table of `tariffs.toml`.
#[derive(Deserialize)]
struct ExchangeRatesFile {
    /// The table.
    exchange_rates: ExchangeRates,
}

/// Fixed rough rates to euro, for prices that booking sites quote in another currency.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct ExchangeRates {
    /// Euro for one Swiss franc.
    pub chf_to_eur: f64,
    /// Euro for one Polish zloty.
    pub pln_to_eur: f64,
    /// Euro for one Swedish krona.
    pub sek_to_eur: f64,
    /// Euro for one Danish krone.
    pub dkk_to_eur: f64,
    /// Euro for one Hungarian forint.
    pub huf_to_eur: f64,
}

impl ExchangeRates {
    /// Returns euro for one unit of a currency, by its ISO code, or `None` for a currency the
    /// table does not know.
    pub fn euro_per(&self, currency: &str) -> Option<f64> {
        match currency {
            "EUR" => Some(1.0),
            "CHF" => Some(self.chf_to_eur),
            "PLN" => Some(self.pln_to_eur),
            "SEK" => Some(self.sek_to_eur),
            "DKK" => Some(self.dkk_to_eur),
            "HUF" => Some(self.huf_to_eur),
            _ => None,
        }
    }
}

/// Reads the exchange rates from the text of `tariffs.toml`.
pub(crate) fn exchange_rates(text: &str) -> Result<ExchangeRates, FareDataError> {
    let file: ExchangeRatesFile =
        toml::from_str(text).map_err(|source| FareDataError::Invalid {
            file: "tariffs.toml",
            source,
        })?;
    Ok(file.exchange_rates)
}

/// Reads the booking windows from the text of `booking_windows.toml`.
pub(crate) fn windows_from_toml(text: &str) -> Result<Vec<BookingWindow>, FareDataError> {
    let file: WindowsFile = toml::from_str(text).map_err(|source| FareDataError::Invalid {
        file: "booking_windows.toml",
        source,
    })?;
    Ok(file.window)
}

#[cfg(test)]
mod tests {
    use btt_model::RideTrackLength;

    use super::*;
    use crate::FareData;

    #[test]
    fn the_czech_formula_matches_the_published_prices() {
        let data = FareData::bundled().unwrap();
        let tariff = &data.tariffs[0];
        // Published prices in crowns for 25, 100 and 250 km, converted at the file's rate.
        for (kilometres, crowns) in [(25.0, 68.0), (100.0, 221.0), (250.0, 527.0)] {
            let euro = tariff.price_euro(kilometres);
            assert!(
                (euro - crowns * 0.041).abs() < 0.05,
                "{kilometres} km gives {euro}"
            );
        }
    }

    #[test]
    fn the_tariff_prices_only_domestic_runs() {
        let data = FareData::bundled().unwrap();
        let tariff = &data.tariffs[0];
        let ride = |from, to| RideFacts {
            from_country: Some(from),
            to_country: Some(to),
            operator: "cd",
            category: "EC",
            distance_kilometres: 100.0,
            track_length: None,
            offers_berths: false,
            train: "",
            date: None,
            from_station: "",
            to_station: "",
        };
        assert!(tariff.price_run(&[ride("CZ", "CZ")]).is_some());
        assert!(tariff.price_run(&[ride("CZ", "AT")]).is_none());
        assert!(
            tariff
                .price_run(&[ride("CZ", "CZ"), ride("CZ", "SK")])
                .is_none()
        );
    }

    /// Returns the bundled length tariff with an id.
    fn length_tariff(id: &str) -> LengthTariff {
        length_tariffs_from_toml(crate::TARIFFS_TOML)
            .unwrap()
            .into_iter()
            .find(|tariff| tariff.id == id)
            .unwrap()
    }

    #[test]
    fn the_length_tariffs_match_the_published_prices() {
        // Prices from the tables of the sources in `tariffs.toml`, at a distance inside a band
        // and at the longest distance of a band.
        let published = [
            (
                "polish-regional-basic",
                [(25.0, 11.8), (100.0, 29.7), (250.0, 46.3)],
            ),
            (
                "pkp-intercity-basic",
                [(40.0, 15.0), (100.0, 33.0), (250.0, 62.0)],
            ),
            (
                "mav-domestic",
                [(10.0, 400.0), (100.0, 1860.0), (600.0, 6400.0)],
            ),
        ];
        for (id, prices) in published {
            let tariff = length_tariff(id);
            for (kilometres, price) in prices {
                assert!(
                    (tariff.local_price(kilometres) - price).abs() < 0.001,
                    "{id} at {kilometres} km"
                );
            }
        }
    }

    #[test]
    fn bands_use_the_distance_in_whole_kilometres() {
        let tariff = length_tariff("polish-regional-basic");
        for (kilometres, price) in [(25.4, 11.8), (25.6, 12.7)] {
            assert!(
                (tariff.local_price(kilometres) - price).abs() < 1e-9,
                "{kilometres} km"
            );
        }
    }

    #[test]
    fn a_curve_gives_the_price_between_its_points_in_steps() {
        let points =
            [(10.0, 4.0), (20.0, 6.02)].map(|(kilometres, price)| CurvePoint { kilometres, price });
        let tariff = LengthTariff {
            prices: LengthPrices::Curve(points.to_vec()),
            ..length_tariff("ns-second-class")
        };
        for (kilometres, price) in [
            (5.0, 4.0),
            (10.0, 4.0),
            (15.0, 5.0),
            (20.0, 6.0),
            (90.0, 6.0),
        ] {
            assert!(
                (tariff.local_price(kilometres) - price).abs() < 1e-9,
                "{kilometres} km"
            );
        }
    }

    #[test]
    fn each_tariff_uses_its_own_track_length() {
        let known = Some(RideTrackLength {
            along_stops_metres: 54_000,
            shortest_metres: 52_000,
        });
        let ride = |operator, country, track_length| RideFacts {
            from_country: Some(country),
            to_country: Some(country),
            operator,
            category: "IC",
            distance_kilometres: 50.0,
            track_length,
            offers_berths: false,
            train: "",
            date: None,
            from_station: "",
            to_station: "",
        };
        let polish = |track| ride("koleje-wielkopolskie", "PL", track);
        let tariff = length_tariff("polish-regional-basic");
        assert_eq!(
            tariff.tariff_kilometres(&[polish(known), polish(None)]),
            Some(104.0)
        );
        let dutch = |track| ride("ns", "NL", track);
        let tariff = length_tariff("ns-second-class");
        assert_eq!(tariff.tariff_kilometres(&[dutch(known)]), Some(52.0));
        assert_eq!(tariff.tariff_kilometres(&[dutch(known), dutch(None)]), None);
    }

    #[test]
    fn a_length_tariff_covers_only_its_operators_and_categories() {
        let tariff = length_tariff("pkp-intercity-basic");
        let ride = |category, to| RideFacts {
            from_country: Some("PL"),
            to_country: Some(to),
            operator: "pkp-intercity",
            category,
            distance_kilometres: 100.0,
            track_length: None,
            offers_berths: false,
            train: "",
            date: None,
            from_station: "",
            to_station: "",
        };
        assert!(tariff.covers(&[ride("TLK", "PL")]));
        assert!(tariff.covers(&[ride("ic", "PL")]));
        assert!(!tariff.covers(&[ride("EIP", "PL")]));
        assert!(!tariff.covers(&[ride("TLK", "DE")]));
        assert!(!tariff.covers(&[]));
    }

    #[test]
    fn booking_windows_load() {
        let data = FareData::bundled().unwrap();
        assert!(
            data.booking_windows
                .iter()
                .any(|window| window.country == "DE")
        );
    }
}
