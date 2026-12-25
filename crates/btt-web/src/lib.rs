//! The BTT backend for the browser.
//!
//! The web app runs this module in a worker. The page calls `invoke` with the name of a command
//! and its arguments as JSON, which are the same commands and arguments the desktop app has. The
//! module has no live prices, because booking sites do not allow requests from a page.
//!
//! The private modules divide the work. `worker` has the one backend of the web worker and the
//! functions that the page calls on it, and `places` has the functions for place names. `state`
//! runs the commands, `storage` keeps the trips and travellers, `host` calls the functions of
//! the page, and `command` reads the arguments of a command.

mod command;
mod host;
#[cfg(all(test, target_arch = "wasm32"))]
mod page_testing;
mod places;
mod state;
mod storage;
mod worker;

pub use worker::{
    install_bundle, invoke, leg_cache_namespace, load_leg_results, record_manifest, start,
};

pub use places::{
    online_place_extras, photon_reverse_name, photon_reverse_url, photon_search_url,
    provisional_places,
};
