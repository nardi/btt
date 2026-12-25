//! A common space for two devices.
//!
//! Contains [`PrivateKey`] and [`PublicKey`]. Two devices that know the public key of each other
//! derive the same [`SpaceSecret`], so they can exchange objects that no other device can open.
//! This needs no message between the devices, because each of them can derive the secret at any
//! time.

use std::fmt;

use secp256k1::{Parity, Secp256k1, SecretKey, XOnlyPublicKey, ecdh::shared_secret_point};
use serde::{Deserialize, Serialize};

use crate::space::{SpaceSecret, derive_key_material};

/// The private key of a device. The device must not send it to another device.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateKey([u8; 32]);

/// The public key of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PublicKey(pub [u8; 32]);

impl PrivateKey {
    /// Creates a private key from random bytes, or loads a saved key.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Derives the number that the curve uses as the private key.
    ///
    /// The probability that the derived bytes are not a valid key is about 2^-128.
    fn derive_scalar(&self) -> SecretKey {
        SecretKey::from_slice(&derive_key_material(&self.0, b"otw device key"))
            .expect("A derived key is a valid secp256k1 key.")
    }

    /// Derives the public key, which the device sends to other devices.
    pub fn derive_public_key(&self) -> PublicKey {
        let (public_key, _) = self
            .derive_scalar()
            .x_only_public_key(&Secp256k1::signing_only());
        PublicKey(public_key.serialize())
    }

    /// Derives the secret of the space that only this device and one other device can open.
    ///
    /// Returns `None` if the bytes of the other key are not a public key.
    pub fn derive_common_secret(&self, other: &PublicKey) -> Option<SpaceSecret> {
        let other = XOnlyPublicKey::from_slice(&other.0)
            .ok()?
            .public_key(Parity::Even);
        let point = shared_secret_point(&other, &self.derive_scalar());
        // A public key contains only the x coordinate, so the devices can calculate points with a
        // different y coordinate.
        let (x_coordinate, _) = point.split_at(32);
        Some(SpaceSecret::from_bytes(derive_key_material(
            x_coordinate,
            b"otw common secret",
        )))
    }
}

// The key must not appear in a log, so its debug text does not contain it.
impl fmt::Debug for PrivateKey {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("PrivateKey(..)")
    }
}

#[cfg(test)]
mod tests {
    //! Devices with fixed private keys derive the secrets of their common spaces.

    use crate::key_agreement::{PrivateKey, PublicKey};

    /// Each pair of devices has one secret, and a third device cannot derive it.
    #[test]
    fn two_devices_derive_the_same_secret() {
        // The public keys of several devices have an even or an odd y coordinate.
        let keys: Vec<_> = (0..8)
            .map(|byte| PrivateKey::from_bytes([byte; 32]))
            .collect();
        for first in &keys {
            for second in &keys {
                let secret = first
                    .derive_common_secret(&second.derive_public_key())
                    .unwrap();
                assert_eq!(
                    second.derive_common_secret(&first.derive_public_key()),
                    Some(secret.clone())
                );
                for third in keys.iter().filter(|key| *key != first && *key != second) {
                    assert_ne!(
                        third.derive_common_secret(&first.derive_public_key()),
                        Some(secret.clone())
                    );
                }
            }
        }
    }

    /// Another derivation would disconnect the devices that already have keys.
    #[test]
    fn the_common_secret_is_fixed() {
        let first = PrivateKey::from_bytes([1; 32]);
        let second = PrivateKey::from_bytes([2; 32]).derive_public_key();
        let secret = first.derive_common_secret(&second).unwrap();
        assert_eq!(
            secret.derive_space_id().0,
            [
                0xbe, 0xde, 0x4f, 0x0b, 0xe5, 0x22, 0x83, 0x26, 0x2e, 0x85, 0x6f, 0x4b, 0x0b, 0xdf,
                0xf5, 0x7b, 0x42, 0x2c, 0x2d, 0x72, 0xd5, 0xd3, 0x43, 0x2a, 0x76, 0xa3, 0x14, 0x32,
                0xc1, 0x7d, 0x12, 0xa7
            ]
        );
    }

    /// Not all 32-byte values are public keys.
    #[test]
    fn bytes_that_are_not_a_public_key_have_no_common_secret() {
        let key = PrivateKey::from_bytes([1; 32]);
        assert_eq!(key.derive_common_secret(&PublicKey([255; 32])), None);
        assert_eq!(format!("{key:?}"), "PrivateKey(..)");
    }
}
