//! Synchronization of trips and travellers between devices and people.
//!
//! The crate defines what BTT stores in `otw` spaces, and which spaces each device opens. The
//! desktop app and the web app both use it, so the crate has no database, clock or network. The
//! application saves each [`SessionChange`] in its own storage, and it sends the relay messages
//! through its own connections.
//!
//! Each shared trip is an object in a space of its own. Each device also has a personal space. It
//! contains the keys of the trips, the travellers and the keys of paired devices. Each pair of
//! devices of a user has a space that only these two devices can open. When the user unpairs a
//! device, the other devices use these spaces to exchange the new keys.
//!
//! The crate `otw-devices` pairs the devices and stores their keys.
//!
//! - [`session`] contains [`Session`], which performs the actions of the user.
//! - [`identity`] contains the ID and the name of a user.
//! - [`record`] contains the format of the objects of BTT.
//! - [`invitation`] contains the text format of pairing codes and trip keys.

pub mod identity;
pub mod invitation;
pub mod record;
pub mod session;

pub use invitation::{Invitation, InvitationError, InvitationKind, PairingCode};
pub use otw::{Blob, ConnectionId, CopyId, Environment, SlotId, SpaceId, StorageChange};
pub use otw_devices::{DeviceId, DeviceKeys};
pub use otw_nostr::KEEPALIVE_MESSAGE;
pub use session::{
    CONFIRMATION_TIMEOUT, DeviceContent, PairedDevice, RELAY_URLS, RelayAnswer, SavedHead,
    SavedTrip, Session, SessionChange, ShareRight, SyncError, SynchronizationScope,
    SynchronizationSettings, SynchronizationStatus, TripAuthor, TripDelivery, TripEditability,
    TripSharing, TripSynchronization,
};
