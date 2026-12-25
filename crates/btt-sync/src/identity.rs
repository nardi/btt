//! The identity of a user.
//!
//! Contains [`UserId`] and [`UserName`], which other devices receive. The keys and the IDs of the
//! devices are in [`otw_devices::keys`].

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Identifies a user in the trips that they save.
///
/// The ID is random. It is not a proof, because each person who can edit a trip can write any ID.
/// The default value is an unknown user.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UserId(pub Uuid);

impl UserId {
    /// Returns the short text that separates two people with the same name.
    pub fn create_short_code(self) -> String {
        let mut code = self.0.simple().to_string();
        code.truncate(4);
        code
    }
}

/// The name of a user. The order is the order in time, so the highest name is the current one.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UserName {
    /// The time when the user chose the name, in seconds since the Unix epoch.
    pub chosen_at: u64,
    /// The name, or an empty text before the user chose one.
    pub text: String,
}
