//! The BigTrainTrip desktop app: Tauri setup, commands and shared state.
//!
//! `app` starts the app and `bindings` lists the commands for the frontend. The commands are in
//! `commands`, `timetable_commands`, `sharing`, `problem_report` and `portable`. They share the
//! `AppState` of `state`. The other modules contain what the commands need: the live prices of
//! booking sites, the price model, the timetable downloads and the log for problem reports.

mod app;
#[cfg(test)]
mod app_testing;
mod bindings;
mod booking_links;
mod booking_page;
mod commands;
mod live_quote_log;
mod log_buffer;
mod place_naming;
mod portable;
mod price_learning;
mod price_seed;
mod probe;
mod problem_report;
mod quote_refresh;
mod sharing;
mod site_quotes;
mod state;
mod ticket_report;
mod timetable_commands;
mod timetable_updates;
mod webview_quotes;

pub use app::run;
pub use bindings::{TYPESCRIPT_BINDINGS_PATH, specta_builder, typescript_exporter};
