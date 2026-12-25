//! The keys of a device.
//!
//! Contains [`DeviceKeys`], the keys that a device saves, and [`DeviceId`], which other devices
//! receive. A [`KeyChange`] replaces the keys of all private data after the user unpairs a device.

use std::collections::BTreeSet;

use otw::{Environment, PrivateKey, PublicKey, SpaceSecret};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Identifies a device. It is the first half of the public key of the device.
///
/// The default value is an unknown device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DeviceId(pub Uuid);

impl DeviceId {
    /// Returns the ID of the device with this public key.
    pub fn from_public_key(key: &PublicKey) -> Self {
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&key.0[..16]);
        Self(Uuid::from_bytes(bytes))
    }
}

/// The keys of a device. The device must not send its private key to another device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKeys {
    /// The key for the spaces that this device has in common with one other device.
    pub private_key: PrivateKey,
    /// The base secret of the personal space.
    pub personal_secret: SpaceSecret,
    /// The changes that replace the keys of the private data. They only increase in number.
    pub key_changes: BTreeSet<KeyChange>,
    /// The secrets of the spaces where another group of devices receives the key changes of this
    /// group. They stay open so that the device can upload its records at a later time.
    pub pairing_spaces: Vec<SpaceSecret>,
}

impl DeviceKeys {
    /// Creates the keys of a device that is not paired.
    pub fn create(environment: &mut Environment) -> Self {
        Self {
            private_key: PrivateKey::from_bytes(environment.create_random_bytes()),
            personal_secret: SpaceSecret::from_bytes(environment.create_random_bytes()),
            key_changes: BTreeSet::new(),
            pairing_spaces: Vec::new(),
        }
    }

    /// Derives the ID of this device.
    pub fn derive_device_id(&self) -> DeviceId {
        DeviceId::from_public_key(&self.private_key.derive_public_key())
    }
}

/// Replaces the keys of all private data, so that one device can no longer read later versions.
///
/// The devices that keep their access receive the secret. The removed device receives only the
/// information that it was removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyChange {
    /// The random secret.
    secret: [u8; 16],
    /// The device that lost its access.
    pub removed_device: DeviceId,
}

impl KeyChange {
    /// The number of bytes in a pairing code for each change.
    pub(crate) const LENGTH: usize = 32;

    /// Creates a change that removes a device.
    pub fn create(removed_device: DeviceId, environment: &mut Environment) -> Self {
        Self {
            secret: environment.create_random_bytes(),
            removed_device,
        }
    }

    pub(crate) fn to_bytes(self) -> [u8; Self::LENGTH] {
        let mut bytes = [0; Self::LENGTH];
        bytes[..16].copy_from_slice(&self.secret);
        bytes[16..].copy_from_slice(self.removed_device.0.as_bytes());
        bytes
    }

    pub(crate) fn from_bytes(bytes: [u8; Self::LENGTH]) -> Self {
        let (secret, device) = bytes.split_at(16);
        let copy_half = |half: &[u8]| {
            let mut bytes = [0; 16];
            bytes.copy_from_slice(half);
            bytes
        };
        Self {
            secret: copy_half(secret),
            removed_device: DeviceId(Uuid::from_bytes(copy_half(device))),
        }
    }
}

/// Reports whether one of the changes removed a device.
pub(crate) fn is_removed(key_changes: &BTreeSet<KeyChange>, device: DeviceId) -> bool {
    key_changes
        .iter()
        .any(|change| change.removed_device == device)
}

/// Derives the current secret of a private space from its base secret.
///
/// The changes have a fixed order, so all devices with the same changes derive the same secret.
pub fn derive_current_secret(base: &SpaceSecret, key_changes: &BTreeSet<KeyChange>) -> SpaceSecret {
    if key_changes.is_empty() {
        base.clone()
    } else {
        base.combine_secrets(key_changes.iter().copied().map(KeyChange::to_bytes))
    }
}

#[cfg(test)]
mod tests {
    //! Devices with fixed random bytes create their keys.

    use std::collections::BTreeSet;

    use otw::{Environment, SpaceSecret};
    use uuid::Uuid;

    use crate::keys::{DeviceId, DeviceKeys, KeyChange, derive_current_secret, is_removed};

    /// Calls an action with a random source that returns one byte.
    fn use_environment<T>(byte: u8, action: impl FnOnce(&mut Environment) -> T) -> T {
        action(&mut Environment {
            now: 0,
            fill_random_bytes: &mut |bytes| bytes.fill(byte),
        })
    }

    /// The ID of a device is the start of its public key.
    #[test]
    fn the_device_id_is_derived_from_the_private_key() {
        let keys = use_environment(1, DeviceKeys::create);
        let public_key = keys.private_key.derive_public_key();
        let id = keys.derive_device_id();
        assert_eq!(id, DeviceId::from_public_key(&public_key));
        assert_eq!(id.0.as_bytes(), &public_key.0[..16]);
        assert_eq!(keys.key_changes, BTreeSet::new());
        assert_eq!(keys.pairing_spaces, []);
    }

    /// Each set of changes has another secret.
    #[test]
    fn key_changes_replace_the_secret() {
        let base = SpaceSecret::from_bytes([1; 32]);
        let removed = DeviceId(Uuid::from_bytes([2; 16]));
        let first = use_environment(3, |environment| KeyChange::create(removed, environment));
        let second = use_environment(4, |environment| KeyChange::create(removed, environment));
        assert_eq!(first.removed_device, removed);
        assert_eq!(derive_current_secret(&base, &BTreeSet::new()), base);
        let after_first = derive_current_secret(&base, &[first].into());
        let after_both = derive_current_secret(&base, &[second, first].into());
        assert_ne!(after_first, base);
        assert_ne!(after_both, after_first);
        assert_eq!(
            derive_current_secret(&base, &[first, second].into()),
            after_both
        );
    }

    /// A change removes only its device.
    #[test]
    fn a_change_removes_one_device() {
        let removed = DeviceId(Uuid::from_u128(1));
        let change = use_environment(3, |environment| KeyChange::create(removed, environment));
        let key_changes = BTreeSet::from([change]);
        assert!(is_removed(&key_changes, removed));
        assert!(!is_removed(&key_changes, DeviceId(Uuid::from_u128(2))));
    }
}
