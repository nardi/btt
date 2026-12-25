//! A transport for `otw` that uses Nostr relays as stores.
//!
//! Contains [`RelayConnection`], which converts the commands of `otw` to relay messages and relay
//! messages to events of `otw`, and [`RelayPool`], which delays the uploads to a group of relays.
//! Neither has network access, because the desktop app and the web app open a `WebSocket` in
//! different ways.
//!
//! Each blob is in one addressable event, as defined in
//! [NIP-01](https://github.com/nostr-protocol/nips/blob/master/01.md):
//!
//! | `otw`    | Nostr                    |
//! | -------- | ------------------------ |
//! | Space ID | `pubkey`                 |
//! | Slot ID  | `d` tag, in hexadecimal  |
//! | Sequence | `created_at`             |
//! | Blob     | `content`, in base64     |
//!
//! A relay stores only the addressable event with the highest `created_at` for each `pubkey` and
//! `d` tag. This is the same rule as for a slot.
//!
//! A download can miss events if a relay stores more events with one `created_at` than it returns
//! for one request. The download still contains all older events. A [`Client`](otw::Client) spreads
//! many writes over earlier seconds, with [`VERSIONS_PER_SECOND`](otw::VERSIONS_PER_SECOND)
//! versions in each, so one writer does not fill a page of a typical relay. A relay with a much
//! lower limit, or several devices that write many objects at the same time, can still cause this.

mod event;
mod relay_connection;
mod relay_pool;

pub use relay_connection::{KEEPALIVE_MESSAGE, RelayConnection, RelayOutput};
pub use relay_pool::{
    LONGEST_UPLOAD_DELAY, QUIET_PERIOD, RelayPool, UPLOAD_BURST, UPLOADS_PER_MINUTE, UploadPriority,
};
