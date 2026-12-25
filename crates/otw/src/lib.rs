//! `otw` (One Train Working) shares objects between devices, with single ownership and move/clone
//! semantics.
//!
//! Each copy of an object has one owner, which is the device that saved the copy last. An edit
//! moves the ownership of the copy to the device that edits it. If two devices edit the same copy
//! before they receive the edit of each other, the copy is cloned, and each clone has its own
//! owner. No edit is discarded, and the user does not have to select one.
//!
//! The name refers to the railway rule that only the train that has the token can enter a section
//! of single track.
//!
//! The crate contains the ownership rules, the encryption, and the comparison between a device and
//! a store. It does not access a clock, a random source, a disk or a network. The application
//! supplies these, so that a test can run any order of operations. A transport is a separate crate,
//! because the ownership rules do not depend on one.
//!
//! - [`replica`] contains the ownership rules.
//! - [`space`] contains the keys and the encryption.
//! - [`key_agreement`] contains the keys of a device, for a space that only two devices can open.
//! - [`transport`] contains the messages between this crate and a transport.
//! - [`reconciler`] finds the differences between a device and one store.
//! - [`client`] connects these modules for all spaces and stores of an application.
//! - [`memory_store`] is a store in memory for tests.

pub mod client;
pub mod key_agreement;
pub mod memory_store;
pub mod reconciler;
pub mod replica;
pub mod space;
pub mod transport;

/// Compiles and runs the code in `README.md` as a documentation test.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExample;

pub use client::{
    Client, ClientError, ConnectionId, StorageChange, StoredHead, VERSIONS_PER_SECOND,
};
pub use key_agreement::{PrivateKey, PublicKey};
pub use replica::{
    Content, CopyId, Environment, ObjectId, Replica, Sequence, SlotId, Version, VersionMap,
};
pub use space::{
    Blob, BlobError, ReadKey, SealError, SigningKey, SpaceAccess, SpaceId, SpaceSecret,
};
pub use transport::{TransportCommand, TransportEvent};
