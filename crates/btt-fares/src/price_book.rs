//! `PriceBook`, which tries the sources that price a single ticket from the most to the least
//! exact.
//!
//! It also contains `FreeTravel`, the source for countries where trains cost nothing.

use btt_model::{EuroCents, Price, PriceKind, PriceSource};

use crate::FareData;
use crate::night_fares::NightTrainTickets;
use crate::price_source::{RideFacts, TicketPriceSource};

/// The price sources in the order they are tried.
pub struct PriceBook {
    /// Sources from the most to the least exact. The last one prices every run.
    sources: Vec<Box<dyn TicketPriceSource>>,
}

impl PriceBook {
    /// Builds the book of the sources that the data files provide.
    pub fn from_data(data: &FareData) -> Self {
        let mut sources: Vec<Box<dyn TicketPriceSource>> = vec![Box::new(FreeTravel::LUXEMBOURG)];
        sources.extend(
            data.tariffs
                .iter()
                .map(|tariff| Box::new(tariff.clone()) as Box<dyn TicketPriceSource>),
        );
        sources.push(Box::new(NightTrainTickets(data.night_fares.clone())));
        sources.push(Box::new(data.price_model.clone()));
        Self { sources }
    }

    /// Builds a book from the given sources. The last one has to price every run.
    pub fn from_sources(sources: Vec<Box<dyn TicketPriceSource>>) -> Self {
        Self { sources }
    }

    /// Returns the price of one ticket that covers the run, from the first source that knows it.
    ///
    /// # Panics
    ///
    /// Panics when no source prices the run, which the last source of a book never allows.
    pub fn price_run(&self, run: &[RideFacts<'_>]) -> Price {
        self.sources
            .iter()
            .find_map(|source| source.price_run(run))
            .expect("the last source of a price book prices every run")
    }
}

/// A country where trains inside the country cost nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FreeTravel {
    /// The two-letter code of the country.
    pub(crate) country: &'static str,
    /// What the traveller should know, for the price note.
    pub(crate) note: &'static str,
}

impl FreeTravel {
    /// Public transport inside Luxembourg is free in second class.
    pub(crate) const LUXEMBOURG: Self = Self {
        country: "LU",
        note: "Public transport inside Luxembourg is free in second class. First class needs a \
               ticket.",
    };
}

impl TicketPriceSource for FreeTravel {
    fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price> {
        let inside = !run.is_empty()
            && run.iter().all(|ride| {
                ride.from_country == Some(self.country) && ride.to_country == Some(self.country)
            });
        inside.then(|| Price {
            low: EuroCents::ZERO,
            high: EuroCents::ZERO,
            kind: PriceKind::Formula,
            source: PriceSource {
                name: "Free public transport".into(),
                note: self.note.into(),
                as_of: None,
                page: None,
            },
            original: None,
        })
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `PriceBook` and `FreeTravel`.

    use btt_model::{EuroCents, PriceKind};

    use crate::FareData;
    use crate::price_book::{FreeTravel, PriceBook};
    use crate::price_source::{RideFacts, TicketPriceSource};

    /// Returns a regional ride of 30 km between two countries, or inside one country.
    fn ride<'a>(from: &'a str, to: &'a str) -> RideFacts<'a> {
        RideFacts {
            from_country: Some(from),
            to_country: Some(to),
            operator: "cfl",
            category: "RE",
            distance_kilometres: 30.0,
            offers_berths: false,
            train: "",
            date: None,
        }
    }

    /// The book of the data files prices free rides as free and estimates other rides.
    #[test]
    fn the_book_takes_the_first_source_that_knows_the_run() {
        let data = FareData::bundled().unwrap();
        let book = PriceBook::from_data(&data);
        assert_eq!(book.price_run(&[ride("LU", "LU")]).high, EuroCents::ZERO);
        let across_the_border = book.price_run(&[ride("LU", "BE")]);
        assert_eq!(across_the_border.kind, PriceKind::Range);
        assert!(across_the_border.high > EuroCents::ZERO);
    }

    /// Trains inside Luxembourg are free, and a run that leaves the country is not.
    #[test]
    fn trains_inside_luxembourg_are_free() {
        let free = FreeTravel::LUXEMBOURG;
        let price = free.price_run(&[ride("LU", "LU")]).unwrap();
        assert_eq!(price.high, EuroCents::ZERO);
        assert!(free.price_run(&[ride("LU", "BE")]).is_none());
        assert!(
            free.price_run(&[ride("LU", "LU"), ride("LU", "FR")])
                .is_none()
        );
    }
}
