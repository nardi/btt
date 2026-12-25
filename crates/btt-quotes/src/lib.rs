//! Live price quotes from the booking sites of operators.
//!
//! These sources are unofficial. They read what a booking site's own web page reads, so they
//! can break without notice and can be blocked. Each source is in its own module and is meant to
//! be switched off by default.
//!
//! `error` states why a quote could not be fetched, `limiter` spaces requests out and `store`
//! keeps answers between requests. `site` holds what the sites that answer a search with their
//! connections have in common, and `dsb`, `eurostar`, `italo`, `koleo`, `mav`, `regiojet`,
//! `renfe`, `sj` and `snalltaget` are such sites. `db`, `european_sleeper`, `ns`, `obb`, `sbb`
//! and `trenitalia` each have a service of their own. `ecb` gives exchange rates for the prices
//! in other currencies.

pub mod db;
pub mod dsb;
pub mod ecb;
mod error;
pub mod european_sleeper;
pub mod eurostar;
pub mod italo;
mod js_literal;
pub mod koleo;
pub mod limiter;
pub mod mav;
pub mod ns;
pub mod obb;
pub mod regiojet;
pub mod renfe;
pub mod sbb;
pub mod site;
#[cfg(test)]
mod site_testing;
pub mod sj;
pub mod snalltaget;
pub mod store;
pub mod trenitalia;

pub use error::QuoteError;
pub use limiter::RequestLimiter;
pub use site::{ConnectionSearch, ConnectionSource, SiteConnection, SiteService, find_connection};
pub use store::{MemoryStore, QuoteStore};
