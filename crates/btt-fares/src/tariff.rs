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
