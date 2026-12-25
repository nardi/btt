//! Prices of tickets, the Interrail pass catalogue and the seat reservation rules.
//!
//! [`FareData`] reads the data files of the repository, which are compiled into the crate. Pricing
//! therefore needs no files at run time and no network.
//!
//! A [`PriceBook`] prices a ticket with a list of sources in order. Each source implements
//! [`TicketPriceSource`] and receives the [`RideFacts`] of the rides that the ticket covers. The
//! sources are free travel inside a country, the distance tariffs, the fares of night trains and,
//! last, the price model.
//!
//! The price model learns from live prices, and a [`PriceTable`] contains a snapshot of it for a
//! search. The pass catalogue and the reservation rules give the costs for a traveller with an
//! Interrail pass. The station tables match a station to the code of a booking site.

mod country;
mod error;
mod fare_data;
mod italo;
mod night_fares;
mod passes;
mod price_book;
mod price_model;
mod price_row;
mod price_source;
mod price_table;
mod reservations;
mod station_table;
mod tariff;

pub use fare_data::FareData;

pub use price_book::PriceBook;
pub use price_source::{RideFacts, TicketPriceSource};

pub use price_model::{PriceEstimate, PriceModel, SharedPriceModel, TrainKind, seed_observations};
pub use price_row::PriceRow;
pub use price_table::{PriceTable, RouteClass};

pub use night_fares::{
    Accommodation, MeasureScore, NightEstimate, NightFares, NightOperator, PriceBasis,
};

pub use passes::{PassCatalogue, PassKind, PassType, PriceAgeGroup, Validity};
pub use reservations::{ReservationMode, ReservationRule, ReservationRules, RuleScope, SeatFee};

pub use country::country_of_time_zone;
pub use italo::{ItaloStation, ItaloStations};
pub use station_table::{CodedStation, StationTable};

pub use tariff::{BookingWindow, DistanceTariff, ExchangeRates};

pub use error::FareDataError;
