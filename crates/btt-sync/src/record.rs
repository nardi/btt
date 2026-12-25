//! The format of the objects in the spaces of the devices and in the space of a trip.
//!
//! Both formats are JSON, because an older app can then read the known fields of a newer format.

use std::io::{Read, Write};

use btt_model::{
    CURRENT_TRIP_SCHEMA_VERSION, Traveller, Trip, TripDocumentError, TripId,
    trip_from_document_value,
};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use otw::SpaceAccess;
use otw_devices::{AppRecord, DeviceId, LinkedSpace};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::identity::{UserId, UserName};

/// The highest length of the JSON text of a trip. The limit prevents that a small object of an
/// editor uses all memory after decompression.
const MAXIMUM_TRIP_LENGTH: u64 = 8 * 1024 * 1024;

/// A record of BTT in a personal space.
///
/// The group of devices stores it next to its own records, so a variant must not have the name of a
/// [`GroupRecord`](otw_devices::GroupRecord) variant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PersonalRecord {
    /// A trip that the user can open.
    TripAccess {
        /// The keys of the space that contains the trip. For [`TripRelation::Private`], this is the
        /// base secret, and the key changes apply to it.
        access: SpaceAccess,
        /// How the user is connected to the trip.
        relation: TripRelation,
    },
    /// A traveller profile. The object ID is the traveller ID.
    Traveller(Traveller),
}

impl AppRecord for PersonalRecord {
    type Profile = UserProfile;

    fn linked_space(&self) -> Option<LinkedSpace> {
        match self {
            Self::TripAccess { access, relation } => Some(relation.link_space(access)),
            Self::Traveller(_) => None,
        }
    }
}

/// What a device tells the other devices about its user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserProfile {
    /// The ID that this device created for the user.
    pub user: UserId,
    /// The name of the user, as this device knows it.
    pub user_name: UserName,
}

/// How the user is connected to a trip. If a trip has several records, the highest relation
/// applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TripRelation {
    /// The user added the trip and did not share it.
    Private,
    /// The user opened the link of another person.
    ReceivedByLink,
    /// The user added the trip and shared it.
    SharedByUser,
}

impl TripRelation {
    /// Returns how a record with this relation and these keys gives access to the space of a trip.
    pub(crate) fn link_space(self, access: &SpaceAccess) -> LinkedSpace {
        match (self, access) {
            (Self::Private, SpaceAccess::Editor(base)) => {
                LinkedSpace::FollowingKeyChanges(base.clone())
            }
            _ => LinkedSpace::FixedKeys(access.clone()),
        }
    }
}

/// The person who saved a version of a trip, and their device. The default value is an unknown
/// author.
///
/// Each person who can edit the trip can write any author, so an author is not a proof.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    /// The name that the person chose, or an empty text.
    pub name: String,
    /// The ID of the person.
    pub user: UserId,
    /// The device that saved the version.
    pub device: DeviceId,
}

/// A trip as other devices receive it.
///
/// The [`TripId`] is not in the encoded form, because it is different on each device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TripRecord {
    /// The trip.
    pub trip: Trip,
    /// The author of the first version.
    pub creator: Author,
    /// The author of this version.
    pub editor: Author,
    /// The time when the editor saved this version, in seconds since the Unix epoch.
    pub edited_at: u64,
}

/// The fields around the trip. The schema version is that of [`btt_model::StoredTrip`].
#[derive(Serialize, Deserialize)]
struct TripEnvelope {
    schema_version: u16,
    creator: Author,
    editor: Author,
    edited_at: u64,
    trip: Value,
}

/// The reason why a trip cannot be decoded.
#[derive(Debug, thiserror::Error)]
pub enum TripRecordError {
    /// The value is not compressed JSON with the expected fields.
    #[error("The value is not a trip.")]
    Malformed,
    /// The trip does not have the layout of its schema version.
    #[error(transparent)]
    Document(#[from] TripDocumentError),
}

/// A decoded trip, with information about the app that saved it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedTrip {
    /// The trip with the known fields.
    pub record: TripRecord,
    /// Whether a newer app saved the trip. It can then have fields that this app deletes when it
    /// saves the trip.
    pub needs_newer_app: bool,
}

impl TripRecord {
    /// Encodes the trip as the value of an object.
    pub fn encode(&self) -> Vec<u8> {
        self.encode_with_schema(CURRENT_TRIP_SCHEMA_VERSION)
    }

    pub(crate) fn encode_with_schema(&self, schema_version: u16) -> Vec<u8> {
        let mut trip = serde_json::to_value(&self.trip)
            .expect("A trip contains only values that JSON supports.");
        if let Value::Object(fields) = &mut trip {
            fields.remove("id");
        }
        let envelope = TripEnvelope {
            schema_version,
            creator: self.creator.clone(),
            editor: self.editor.clone(),
            edited_at: self.edited_at,
            trip,
        };
        let json = serde_json::to_vec(&envelope).expect("The fields are valid JSON values.");
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
        encoder
            .write_all(&json)
            .and_then(|()| encoder.finish())
            .expect("Writing to memory does not fail.")
    }

    /// Decodes a trip and gives it an ID.
    ///
    /// # Errors
    ///
    /// Returns a [`TripRecordError`] if the value is not a trip, or if a newer app changed the
    /// layout so that this app cannot read the trip.
    pub fn decode(value: &[u8], trip_id: TripId) -> Result<DecodedTrip, TripRecordError> {
        let mut json = Vec::new();
        DeflateDecoder::new(value)
            .take(MAXIMUM_TRIP_LENGTH)
            .read_to_end(&mut json)
            .map_err(|_| TripRecordError::Malformed)?;
        let mut envelope: TripEnvelope =
            serde_json::from_slice(&json).map_err(|_| TripRecordError::Malformed)?;
        if let Value::Object(fields) = &mut envelope.trip {
            fields.insert("id".to_owned(), Value::from(trip_id.0.to_string()));
        }
        let trip = trip_from_document_value(serde_json::json!({
            "schema_version": envelope.schema_version.min(CURRENT_TRIP_SCHEMA_VERSION),
            "trip": envelope.trip,
        }))?;
        Ok(DecodedTrip {
            record: Self {
                trip,
                creator: envelope.creator,
                editor: envelope.editor,
                edited_at: envelope.edited_at,
            },
            needs_newer_app: envelope.schema_version > CURRENT_TRIP_SCHEMA_VERSION,
        })
    }
}

#[cfg(test)]
mod tests {
    //! Each record has a fixed JSON text, because paired devices can have other versions of the app.

    use otw::{PublicKey, ReadKey, SpaceAccess, SpaceId, SpaceSecret};
    use otw_devices::{DeviceId, DeviceRecord, GroupRecord, KeyChange};
    use uuid::Uuid;

    use crate::identity::{UserId, UserName};
    use crate::record::{PersonalRecord, TripRelation, UserProfile};

    /// Formats 32 equal bytes as a JSON array.
    fn format_bytes(byte: u8) -> String {
        format!("[{}]", vec![byte.to_string(); 32].join(","))
    }

    fn check_format(record: &GroupRecord<PersonalRecord>, json: &str) {
        assert_eq!(String::from_utf8(record.encode().unwrap()).unwrap(), json);
        assert_eq!(GroupRecord::decode(json.as_bytes()).as_ref(), Some(record));
    }

    /// Checks the format of a record of BTT.
    fn check_app_format(record: PersonalRecord, json: &str) {
        check_format(&GroupRecord::App(record), json);
    }

    /// The records of trips contain the keys and the relation.
    #[test]
    fn trip_records_have_a_fixed_format() {
        check_app_format(
            PersonalRecord::TripAccess {
                access: SpaceAccess::Editor(SpaceSecret::from_bytes([1; 32])),
                relation: TripRelation::Private,
            },
            &format!(
                r#"{{"TripAccess":{{"access":{{"Editor":{}}},"relation":"Private"}}}}"#,
                format_bytes(1)
            ),
        );
        check_app_format(
            PersonalRecord::TripAccess {
                access: SpaceAccess::Viewer {
                    space: SpaceId([2; 32]),
                    read_key: ReadKey([3; 32]),
                },
                relation: TripRelation::ReceivedByLink,
            },
            &format!(
                r#"{{"TripAccess":{{"access":{{"Viewer":{{"space":{},"read_key":{}}}}},"relation":"ReceivedByLink"}}}}"#,
                format_bytes(2),
                format_bytes(3)
            ),
        );
    }

    /// A traveller record contains the traveller.
    #[test]
    fn traveller_records_have_a_fixed_format() {
        let json = concat!(
            r#"{"Traveller":{"id":"01010101-0101-0101-0101-010101010101","name":"Alice","#,
            r#""birth_date":"1990-01-01","residence_country":"NL","travel_class":"Second","#,
            r#""discount_cards":[],"owned_pass":null,"accompanying_traveller":null}}"#,
        );
        let Some(GroupRecord::App(PersonalRecord::Traveller(traveller))) =
            GroupRecord::decode(json.as_bytes())
        else {
            panic!("The text is a traveller.");
        };
        assert_eq!(traveller.name, "Alice");
        check_app_format(PersonalRecord::Traveller(traveller), json);
    }

    /// The records of paired devices contain their keys and the changes of the keys.
    #[test]
    fn device_records_have_a_fixed_format() {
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
                profile: UserProfile {
                    user: UserId(Uuid::from_bytes([3; 16])),
                    user_name: UserName {
                        chosen_at: 4,
                        text: "Alice".to_owned(),
                    },
                },
                saved_at: 5,
            }),
            &format!(
                concat!(
                    r#"{{"Device":{{"name":"Laptop","public_key":{},"personal_secret":{},"#,
                    r#""user":"03030303-0303-0303-0303-030303030303","#,
                    r#""user_name":{{"chosen_at":4,"text":"Alice"}},"saved_at":5}}}}"#,
                ),
                format_bytes(2),
                format_bytes(1)
            ),
        );
        let change = KeyChange::create(
            DeviceId(Uuid::from_bytes([4; 16])),
            &mut otw::Environment {
                now: 0,
                fill_random_bytes: &mut |bytes| bytes.fill(6),
            },
        );
        check_format(
            &GroupRecord::KeyChanges([change].into()),
            concat!(
                r#"{"KeyChanges":[{"secret":[6,6,6,6,6,6,6,6,6,6,6,6,6,6,6,6],"#,
                r#""removed_device":"04040404-0404-0404-0404-040404040404"}]}"#,
            ),
        );
        check_format(&GroupRecord::Unpaired, r#""Unpaired""#);
    }
}
