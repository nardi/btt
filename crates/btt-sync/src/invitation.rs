//! The text format of pairing codes and trip keys.
//!
//! An invitation is a web link to the app with the keys after the `#`, so that a browser does not
//! send them to the web server. The user can also paste the link in the desktop app.

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use otw::{ReadKey, SpaceAccess, SpaceId, SpaceSecret};
use serde::Serialize;
use specta::Type;

pub use otw_devices::PairingCode;

/// The address of the web app with the start of the fragment.
const INVITATION_ADDRESS: &str = "https://btt.nardilam.nl/app/#join=";

/// The part of a link that comes before the keys, on each address of the web app.
const FRAGMENT_PREFIX: &str = "#join=";

const PAIRING: u8 = 1;
const EDITABLE_TRIP: u8 = 2;
const VIEWABLE_TRIP: u8 = 3;

/// The keys that a user sends to another device or person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invitation {
    /// Gives access to all trips and travellers of the sender.
    Pairing(PairingCode),
    /// Gives access to one trip.
    Trip(SpaceAccess),
}

/// What an invitation gives access to, for the user interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
pub enum InvitationKind {
    /// All trips and travellers of the sender.
    Pairing,
    /// One trip.
    Trip,
}

/// The text is not an invitation, or a part of it is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("The link is not complete, or it is not a BTT link.")]
pub struct InvitationError;

impl Invitation {
    /// Returns what the invitation gives access to.
    pub fn kind(&self) -> InvitationKind {
        match self {
            Self::Pairing(_) => InvitationKind::Pairing,
            Self::Trip(_) => InvitationKind::Trip,
        }
    }

    /// Creates a link that opens the web app.
    pub fn to_link(&self) -> String {
        let mut bytes = Vec::new();
        match self {
            Self::Pairing(code) => {
                bytes.push(PAIRING);
                bytes.extend(code.to_bytes());
            }
            Self::Trip(SpaceAccess::Editor(secret)) => {
                bytes.push(EDITABLE_TRIP);
                bytes.extend(secret.to_bytes());
            }
            Self::Trip(SpaceAccess::Viewer { space, read_key }) => {
                bytes.push(VIEWABLE_TRIP);
                bytes.extend(space.0);
                bytes.extend(read_key.0);
            }
        }
        format!(
            "{INVITATION_ADDRESS}{}",
            BASE64_URL_SAFE_NO_PAD.encode(bytes)
        )
    }

    /// Reads a link, or only the part after `#join=`.
    ///
    /// # Errors
    ///
    /// Returns an [`InvitationError`] if the text does not contain a complete invitation.
    pub fn from_text(text: &str) -> Result<Self, InvitationError> {
        let text = text.trim();
        let encoded = text
            .split_once(FRAGMENT_PREFIX)
            .map_or(text, |(_, encoded)| encoded);
        let bytes = BASE64_URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| InvitationError)?;
        let (kind, keys) = bytes.split_first().ok_or(InvitationError)?;
        let read_secret = || {
            keys.try_into()
                .map(SpaceSecret::from_bytes)
                .map_err(|_| InvitationError)
        };
        match *kind {
            PAIRING => PairingCode::from_bytes(keys)
                .map(Self::Pairing)
                .map_err(|_| InvitationError),
            EDITABLE_TRIP => Ok(Self::Trip(SpaceAccess::Editor(read_secret()?))),
            VIEWABLE_TRIP => {
                let (space, read_key) = keys.split_first_chunk().ok_or(InvitationError)?;
                Ok(Self::Trip(SpaceAccess::Viewer {
                    space: SpaceId(*space),
                    read_key: ReadKey(read_key.try_into().map_err(|_| InvitationError)?),
                }))
            }
            _ => Err(InvitationError),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use otw::Environment;
    use otw_devices::{DeviceId, KeyChange};

    use super::*;

    /// Creates a key change with a secret that contains one value.
    fn create_key_change(byte: u8) -> KeyChange {
        let mut environment = Environment {
            now: 0,
            fill_random_bytes: &mut |bytes| bytes.fill(byte),
        };
        KeyChange::create(DeviceId::default(), &mut environment)
    }

    #[test]
    fn each_invitation_can_be_read_from_its_link() {
        let secret = SpaceSecret::from_bytes([7; 32]);
        let access = SpaceAccess::Editor(secret.clone());
        for invitation in [
            Invitation::Pairing(PairingCode {
                personal_secret: secret.clone(),
                key_changes: BTreeSet::new(),
            }),
            Invitation::Pairing(PairingCode {
                personal_secret: secret,
                key_changes: [1, 2].map(create_key_change).into(),
            }),
            Invitation::Trip(access.to_viewer()),
            Invitation::Trip(access),
        ] {
            let link = invitation.to_link();
            let encoded = link.strip_prefix(INVITATION_ADDRESS).unwrap();
            assert_eq!(Invitation::from_text(&link), Ok(invitation.clone()));
            assert_eq!(
                Invitation::from_text(&format!(" {encoded}\n")),
                Ok(invitation)
            );
            // A messenger can cut off the end of a link.
            for length in 0..encoded.len() {
                assert_eq!(
                    Invitation::from_text(&encoded[..length]),
                    Err(InvitationError)
                );
            }
        }
    }
}
