//! Time zone lookup and place search.
//!
//! The crate turns a position or a name into a place with a time zone. `photon` searches places
//! on a Photon server. `time_zone` finds the time zone of a position and converts its local
//! times. `country` names the country of a time zone. No module imports another one.

pub mod country;
pub mod photon;
pub mod time_zone;

pub use country::country_of_time_zone;
pub use photon::{
    PUBLIC_PHOTON_BASE_URL, PhotonClient, PhotonError, PlaceSearchResults, parse_reverse_answer,
    parse_search_answer, reverse_request_url, search_request_url,
};
pub use time_zone::{TimeZoneFinder, local_time_to_unix_minutes};
