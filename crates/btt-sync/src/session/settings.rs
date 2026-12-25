//! What the application saves for a session, apart from the heads.

use otw_devices::DeviceKeys;
use serde::{Deserialize, Serialize};

use crate::identity::{UserId, UserName};

/// Which data the device sends to the relays.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SynchronizationScope {
    /// The device does not connect to a relay.
    #[default]
    Off,
    /// The device sends only the trips that the user shared or received. Without such a trip, it
    /// does not connect to a relay.
    SharedTrips(DeviceKeys),
    /// The device sends all trips and travellers, because the user paired a device.
    Everything(DeviceKeys),
}

impl SynchronizationScope {
    /// Returns the keys of the device, or `None` if the synchronization is off.
    pub fn find_device_keys(&self) -> Option<&DeviceKeys> {
        match self {
            Self::Off => None,
            Self::SharedTrips(keys) | Self::Everything(keys) => Some(keys),
        }
    }
}

/// The settings that the application saves for the session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedSettings")]
pub struct SynchronizationSettings {
    /// Which data the device sends to the relays, and its keys.
    pub scope: SynchronizationScope,
    /// The ID of the user, or `None` while the synchronization is off. Each device creates one, so
    /// the user has several IDs after a pairing.
    pub user: Option<UserId>,
    /// The name that other people see next to the trips that this user edits. A paired device can
    /// have a newer name.
    pub user_name: UserName,
}

/// The saved form of [`SynchronizationSettings`]. It also reads the settings that have the user ID
/// next to the keys of the scope.
#[derive(Default, Deserialize)]
#[serde(default)]
struct SavedSettings {
    scope: SavedScope,
    user: Option<UserId>,
    user_name: UserName,
}

#[derive(Default, Deserialize)]
enum SavedScope {
    #[default]
    Off,
    SharedTrips(SavedKeys),
    Everything(SavedKeys),
}

#[derive(Deserialize)]
struct SavedKeys {
    #[serde(flatten)]
    keys: DeviceKeys,
    user: Option<UserId>,
}

impl From<SavedSettings> for SynchronizationSettings {
    fn from(saved: SavedSettings) -> Self {
        let (scope, user_next_to_keys) = match saved.scope {
            SavedScope::Off => (SynchronizationScope::Off, None),
            SavedScope::SharedTrips(saved) => {
                (SynchronizationScope::SharedTrips(saved.keys), saved.user)
            }
            SavedScope::Everything(saved) => {
                (SynchronizationScope::Everything(saved.keys), saved.user)
            }
        };
        Self {
            scope,
            user: saved.user.or(user_next_to_keys),
            user_name: saved.user_name,
        }
    }
}
