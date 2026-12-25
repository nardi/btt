//! The Nostr events that contain blobs.

use base64::{Engine, prelude::BASE64_STANDARD};
use otw::{Blob, Sequence, SigningKey, SlotId, SpaceId};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The kind of an event that contains a blob. A relay stores one event of this kind for each
/// `pubkey` and `d` tag.
///
/// The kind has no other registered use. NIP-78 defines kind 30078 for application data, but it
/// recommends that relays send such an event only to its author.
pub const EVENT_KIND: u16 = 31457;

/// The kind of a deletion request, as defined in NIP-09.
const DELETION_KIND: u16 = 5;

/// Identifies an event. It is the SHA-256 hash of the event fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct EventId([u8; 32]);

impl EventId {
    /// Reads an ID in hexadecimal.
    pub fn parse(text: &str) -> Option<Self> {
        parse_hexadecimal(text).map(Self)
    }
}

/// An event with a blob that a relay sent.
#[derive(Debug)]
pub struct StoredEvent {
    pub id: EventId,
    pub space: SpaceId,
    pub slot: SlotId,
    pub sequence: Sequence,
    pub blob: Blob,
}

fn parse_hexadecimal<const LENGTH: usize>(text: &str) -> Option<[u8; LENGTH]> {
    let mut bytes = [0; LENGTH];
    hex::decode_to_slice(text, &mut bytes).ok()?;
    Some(bytes)
}

/// Creates a signed event. The same arguments always result in the same event.
fn create_event(
    key: &SigningKey,
    created_at: Sequence,
    kind: u16,
    tags: &Value,
    content: &str,
) -> (EventId, Value) {
    let public_key = hex::encode(key.space().0);
    // NIP-01 defines the ID as the hash of this array without white space. The strings contain only
    // characters that JSON does not escape.
    let fields = json!([0, public_key, created_at.0, kind, tags, content]).to_string();
    let id: [u8; 32] = Sha256::digest(fields.as_bytes()).into();
    let event = json!({
        "id": hex::encode(id),
        "pubkey": public_key,
        "created_at": created_at.0,
        "kind": kind,
        "tags": tags,
        "content": content,
        "sig": hex::encode(key.sign_digest(id)),
    });
    (EventId(id), event)
}

/// Creates the event that stores a blob in a slot.
pub fn create_blob_event(
    key: &SigningKey,
    slot: SlotId,
    sequence: Sequence,
    blob: &Blob,
) -> (EventId, Value) {
    let tags = json!([["d", format!("{:016x}", slot.0)]]);
    let content = BASE64_STANDARD.encode(&blob.0);
    create_event(key, sequence, EVENT_KIND, &tags, &content)
}

/// Creates a request to delete one event.
///
/// The request has the time of the deleted event. The devices that share a space therefore create
/// the same request, and the relay stores it only once.
pub fn create_deletion_event(key: &SigningKey, event_id: &EventId, sequence: Sequence) -> Value {
    let tags = json!([
        ["e", hex::encode(event_id.0)],
        ["k", EVENT_KIND.to_string()]
    ]);
    create_event(key, sequence, DELETION_KIND, &tags, "").1
}

/// Reads an event with a blob. Returns `None` if the event has another kind, or if its fields do not
/// agree with the blob.
///
/// This function does not verify the signature of the event, because the blob has its own signature.
pub fn read_blob_event(event: &Value) -> Option<StoredEvent> {
    let text_of = |name: &str| event.get(name).and_then(Value::as_str);
    if event.get("kind")?.as_u64()? != u64::from(EVENT_KIND) {
        return None;
    }
    let blob = Blob(BASE64_STANDARD.decode(text_of("content")?).ok()?);
    let (slot, sequence) = blob.read_position()?;
    if event.get("created_at")?.as_u64()? != sequence.0 {
        return None;
    }
    Some(StoredEvent {
        id: EventId::parse(text_of("id")?)?,
        space: SpaceId(parse_hexadecimal(text_of("pubkey")?)?),
        slot,
        sequence,
        blob,
    })
}

#[cfg(test)]
mod tests {
    //! A blob is written to an event and read again.

    use otw::{Blob, Sequence, SlotId, SpaceSecret};
    use serde_json::json;

    use crate::event::{
        EVENT_KIND, EventId, StoredEvent, create_blob_event, create_deletion_event, read_blob_event,
    };

    /// A blob with the slot 2 and the sequence 3.
    fn create_blob() -> Blob {
        let mut bytes = vec![1];
        bytes.extend(2u64.to_be_bytes());
        bytes.extend(3u64.to_be_bytes());
        Blob(bytes)
    }

    /// The event contains the space, the slot, the sequence and the blob.
    #[test]
    fn a_blob_event_can_be_read_again() {
        let key = SpaceSecret::from_bytes([1; 32]).derive_signing_key();
        let (id, event) = create_blob_event(&key, SlotId(2), Sequence(3), &create_blob());
        assert_eq!(event["kind"], EVENT_KIND);
        assert_eq!(EventId::parse(event["id"].as_str().unwrap()), Some(id));
        let StoredEvent {
            space,
            slot,
            sequence,
            blob,
            ..
        } = read_blob_event(&event).unwrap();
        assert_eq!(space, key.space());
        assert_eq!(
            (slot, sequence, blob),
            (SlotId(2), Sequence(3), create_blob())
        );
    }

    /// The time of an event must agree with the sequence in its blob.
    #[test]
    fn an_event_with_another_time_is_ignored() {
        let key = SpaceSecret::from_bytes([1; 32]).derive_signing_key();
        let (_, mut event) = create_blob_event(&key, SlotId(2), Sequence(3), &create_blob());
        event["created_at"] = json!(4);
        assert!(read_blob_event(&event).is_none());
    }

    /// The devices of a space create the same deletion request.
    #[test]
    fn a_deletion_request_names_the_event() {
        let key = SpaceSecret::from_bytes([1; 32]).derive_signing_key();
        let (id, _) = create_blob_event(&key, SlotId(2), Sequence(3), &create_blob());
        let request = create_deletion_event(&key, &id, Sequence(3));
        assert_eq!(request, create_deletion_event(&key, &id, Sequence(3)));
        assert_eq!(request["kind"], 5);
        assert_eq!(
            EventId::parse(request["tags"][0][1].as_str().unwrap()),
            Some(id)
        );
    }
}
