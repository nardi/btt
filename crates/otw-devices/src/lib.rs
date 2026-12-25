//! Pairs the devices of a user, so that they share the records of an application.
//!
//! Each device has a personal space, which is an `otw` space that only its group of devices can
//! open. A pairing code gives a second device access to that space. When the user unpairs a
//! device, the other devices move to new keys.
//!
//! The crate has no clock, random source, disk or network, for the same reason as `otw`. It does
//! not depend on a transport, or on the records of one application.
//!
//! - [`group`] contains the group of devices of one user.
//! - [`keys`] contains the keys of a device and the changes of the keys.
//! - [`pairing_code`] contains the code that one device shows to another device.
//! - [`record`] contains the format of the objects in a personal space.

pub mod group;
#[cfg(test)]
mod group_testing;
pub mod keys;
pub mod pairing_code;
pub mod record;

pub use group::{DeviceGroup, GroupChange, GroupError, KeyUpdate, MembershipUpdate, RecordCopy};
pub use keys::{DeviceId, DeviceKeys, KeyChange, derive_current_secret};
pub use pairing_code::{PairingCode, PairingCodeError};
pub use record::{AppRecord, DeviceRecord, GroupRecord, LinkedSpace};
