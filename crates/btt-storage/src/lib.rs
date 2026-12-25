//! SQLite storage for trips, settings and caches.
//!
//! Trips are stored as JSON documents, because the `.btt` export uses the same document and
//! JSON migrations can edit old documents without old type definitions. Caches use `postcard`,
//! because only BTT reads them and a format change only needs a cache flush.
//!
//! `storage` contains [`Storage`] with the operations on the database, and `schema` contains
//! the migrations of its tables. `trip_document` reads and writes the trip documents, which
//! can be done without a database. `error` contains [`StorageError`].

mod error;
mod schema;
mod storage;
mod trip_document;

pub use error::StorageError;
pub use storage::Storage;
pub use trip_document::{trip_from_document, trip_to_document};
