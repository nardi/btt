//! Builds BTT timetable bundles from GTFS and NeTEx feeds.
//!
//! DuckDB does the relational work: loading and filtering the feeds, matching stations and
//! computing footpaths. Rust resolves times to UTC, merges copies of the same train and
//! assembles the bundle.
//!
//! `config` reads what to build and `download` fetches the inputs into a cache. `pipeline` then
//! runs the build steps on the `database`. `load` and `netex` fill its tables, `load` from a
//! `feed_archive`. `stations` matches the stops of the feeds. `resolve` creates trips with UTC
//! times and `dedup` merges and joins them. `assemble` creates the bundle. After the pipeline,
//! `layout_pages` adds links to train layouts, `report` describes the build and `publish` writes
//! the files to upload. `error` contains the `BuildError` that the errors of the steps convert to.

pub mod assemble;
pub mod config;
pub mod database;
pub mod dedup;
pub mod download;
mod error;
pub mod feed_archive;
#[cfg(test)]
mod feed_testing;
pub mod layout_pages;
pub mod load;
mod netex;
mod pipeline;
pub mod publish;
pub mod report;
mod resolve;
mod stations;

pub use error::{BuildError, NetexError};
pub use pipeline::{FeedInput, PipelineInputs, PipelineOutcome, run_pipeline};
