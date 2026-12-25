//! The link that carries a snapshot in the fragment of a URL, or in a QR code.
//!
//! The encoder writes the snapshot as a bit layout that names no fields. It keeps the bytes as
//! they are or compresses them with raw deflate, whichever is shorter. Then it writes them as
//! one big number in an alphabet and ends the text with two check characters. The first
//! character of the text names the alphabet and whether the bytes are compressed. The web viewer
//! reads the same format.
//!
//! The text of a link, the bit layout, the digits of the alphabets and the dictionaries of names
//! each have private modules. The module `vocabulary` is public, because a test writes the copy of
//! its lists that the web viewer reads.
//!
//! A link for a chat uses the 78 characters a URL fragment may hold, or the 44,190 letters of the
//! compact alphabet for a shorter one. A link for a QR code uses
//! the 43 characters that a QR code packs two to 11 bits in its alphanumeric mode, which keeps
//! the code smaller than any byte-mode text could.

mod bits;
mod cities;
mod codec;
mod compact;
mod error;
mod payload;
mod radix;
mod stations;
mod trains;
pub mod vocabulary;

pub use payload::{
    LinkAlphabet, SnapshotLink, decode_snapshot_link, encode_snapshot_link, encode_snapshot_link_in,
};

pub use error::SnapshotLinkError;

pub use cities::dictionary_cities;
pub(crate) use cities::names_a_city;
