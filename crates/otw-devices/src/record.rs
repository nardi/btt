//! The format of the objects in a personal space.
//!
//! Each object is one [`GroupRecord`], encoded as JSON, because an older app can then read the
//! known fields of a newer format. The group has its own records, and the `App` variant contains
//! the records of the application.

use std::{collections::BTreeSet, fmt::Debug};

use otw::{PublicKey, SpaceAccess, SpaceSecret};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::keys::KeyChange;

/// A record that an application stores in the personal space of a device.
///
/// The JSON of a record must be different from the JSON of the other [`GroupRecord`] variants,
/// so an enum must not have a variant with one of their names.
pub trait AppRecord: Serialize + DeserializeOwned + Clone + Debug + PartialEq {
    /// What the application adds to the description of a device. It must be a struct or a map,
    /// because its fields are in the same JSON object as the fields of the [`DeviceRecord`].
    type Profile: Serialize + DeserializeOwned + Clone + Debug + PartialEq;

    /// Returns the space that this record gives access to, if any.
    fn linked_space(&self) -> Option<LinkedSpace> {
        None
    }
}

/// A space outside the personal spaces that a record gives access to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkedSpace {
    /// The keys of the space stay the same.
    FixedKeys(SpaceAccess),
    /// The keys of the space change after the user unpairs a device. The value is the base
    /// secret of the space.
    FollowingKeyChanges(SpaceSecret),
}

/// The value of an object in a personal space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum GroupRecord<R: AppRecord> {
    /// The base secret of a personal space of another device.
    PairedSpace(SpaceSecret),
    /// A device in the group.
    Device(DeviceRecord<R::Profile>),
    /// The key changes that the devices of the group must apply.
    KeyChanges(BTreeSet<KeyChange>),
    /// Tells a device that the user unpaired it.
    Unpaired,
    /// A record of the application.
    #[serde(untagged)]
    App(R),
}

/// Describes a device to the other devices of its group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord<P> {
    /// The name of the device.
    pub name: String,
    /// The key from which another device derives their common space.
    pub public_key: PublicKey,
    /// The base secret of the personal space that the device owns.
    pub personal_secret: SpaceSecret,
    /// What the application adds to the description.
    #[serde(flatten)]
    pub profile: P,
    /// The time of the last change, in seconds since the Unix epoch. If a device has several
    /// records, the last one applies.
    pub saved_at: u64,
}

impl<R: AppRecord> GroupRecord<R> {
    /// Encodes the record as the value of an object.
    ///
    /// # Errors
    ///
    /// Returns the error of `serde_json` if the record of the application contains a value that
    /// JSON does not support.
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }

    /// Decodes a record. Returns `None` for a record that only a newer app can read.
    pub fn decode(value: &[u8]) -> Option<Self> {
        serde_json::from_slice(value).ok()
    }
}

#[cfg(test)]
mod tests {
    //! The records have a fixed JSON text, because paired devices can have other versions of the
    //! app. The records of the test application are books.

    use otw::{PublicKey, SpaceSecret};
    use serde::{Deserialize, Serialize};

    use crate::record::{AppRecord, DeviceRecord, GroupRecord, LinkedSpace};

    /// A book, or the key of the list of another person.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum Book {
        Title(String),
        List(SpaceSecret),
    }

    /// The owner of a device.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Owner {
        owner: String,
    }

    impl AppRecord for Book {
        type Profile = Owner;

        fn linked_space(&self) -> Option<LinkedSpace> {
            match self {
                Self::Title(_) => None,
                Self::List(secret) => Some(LinkedSpace::FollowingKeyChanges(secret.clone())),
            }
        }
    }

    /// Formats 32 equal bytes as a JSON array.
    fn format_bytes(byte: u8) -> String {
        format!("[{}]", vec![byte.to_string(); 32].join(","))
    }

    fn check_format(record: &GroupRecord<Book>, json: &str) {
        assert_eq!(String::from_utf8(record.encode().unwrap()).unwrap(), json);
        assert_eq!(GroupRecord::decode(json.as_bytes()).as_ref(), Some(record));
    }

    /// The fields of the profile are fields of the device.
    #[test]
    fn group_records_have_a_fixed_format() {
        let secret = SpaceSecret::from_bytes([1; 32]);
        check_format(
            &GroupRecord::PairedSpace(secret.clone()),
            &format!(r#"{{"PairedSpace":{}}}"#, format_bytes(1)),
        );
        check_format(
            &GroupRecord::Device(DeviceRecord {
                name: "Laptop".to_owned(),
                public_key: PublicKey([2; 32]),
                personal_secret: secret,
                profile: Owner {
                    owner: "Alice".to_owned(),
                },
                saved_at: 3,
            }),
            &format!(
                concat!(
                    r#"{{"Device":{{"name":"Laptop","public_key":{},"personal_secret":{},"#,
                    r#""owner":"Alice","saved_at":3}}}}"#,
                ),
                format_bytes(2),
                format_bytes(1)
            ),
        );
        check_format(&GroupRecord::KeyChanges([].into()), r#"{"KeyChanges":[]}"#);
        check_format(&GroupRecord::Unpaired, r#""Unpaired""#);
    }

    /// A record of the application has no additional level in the JSON.
    #[test]
    fn application_records_keep_their_format() {
        let book = Book::Title("Emma".to_owned());
        assert_eq!(book.linked_space(), None);
        check_format(&GroupRecord::App(book), r#"{"Title":"Emma"}"#);

        let secret = SpaceSecret::from_bytes([1; 32]);
        assert_eq!(
            Book::List(secret.clone()).linked_space(),
            Some(LinkedSpace::FollowingKeyChanges(secret))
        );
        assert_eq!(GroupRecord::<Book>::decode(br#"{"Film":1}"#), None);
    }
}
