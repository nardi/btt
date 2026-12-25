//! The code that one device shows, so that another device can join its group.

use std::collections::BTreeSet;

use otw::SpaceSecret;

use crate::keys::KeyChange;

/// The keys that a device needs to join a group of devices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingCode {
    /// The base secret of the personal space of the device that shows the code.
    pub personal_secret: SpaceSecret,
    /// The key changes that the device knows. An older code therefore gives no access after the
    /// user unpairs a device.
    pub key_changes: BTreeSet<KeyChange>,
}

/// The bytes are not a pairing code, or a part of the code is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("The pairing code is not complete.")]
pub struct PairingCodeError;

impl PairingCode {
    /// Encodes the code. An application can add its own text format around these bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        // The number of key changes shows that the end of the code is missing, because a code
        // without its last changes would otherwise be a valid older code.
        let count = u8::try_from(self.key_changes.len()).unwrap_or(u8::MAX);
        let mut bytes = vec![count];
        bytes.extend(self.personal_secret.to_bytes());
        for change in &self.key_changes {
            bytes.extend(change.to_bytes());
        }
        bytes
    }

    /// Decodes a code from the bytes of [`PairingCode::to_bytes`].
    ///
    /// # Errors
    ///
    /// Returns a [`PairingCodeError`] if the number of bytes does not agree with the code.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PairingCodeError> {
        let (&count, rest) = bytes.split_first().ok_or(PairingCodeError)?;
        let (secret, changes) = rest.split_first_chunk().ok_or(PairingCodeError)?;
        if changes.len() != usize::from(count) * KeyChange::LENGTH {
            return Err(PairingCodeError);
        }
        Ok(Self {
            personal_secret: SpaceSecret::from_bytes(*secret),
            key_changes: changes
                .as_chunks()
                .0
                .iter()
                .copied()
                .map(KeyChange::from_bytes)
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    //! Codes are encoded and decoded.

    use otw::{Environment, SpaceSecret};

    use crate::keys::{DeviceId, KeyChange};
    use crate::pairing_code::{PairingCode, PairingCodeError};

    /// A code that lost bytes is not read as an older code.
    #[test]
    fn a_code_can_be_read_only_when_it_is_complete() {
        let mut environment = Environment {
            now: 0,
            fill_random_bytes: &mut |bytes| bytes.fill(2),
        };
        let code = PairingCode {
            personal_secret: SpaceSecret::from_bytes([1; 32]),
            key_changes: [KeyChange::create(DeviceId::default(), &mut environment)].into(),
        };
        let bytes = code.to_bytes();
        assert_eq!(PairingCode::from_bytes(&bytes), Ok(code));
        for length in 0..bytes.len() {
            assert_eq!(
                PairingCode::from_bytes(&bytes[..length]),
                Err(PairingCodeError)
            );
        }
    }
}
