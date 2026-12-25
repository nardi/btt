//! The connection to one relay.
//!
//! Contains [`RelayConnection`], which converts the commands of `otw` to relay messages and relay
//! messages to events of `otw`.

use std::collections::{BTreeMap, BTreeSet};

use otw::{Sequence, SigningKey, SlotId, SpaceId, TransportCommand, TransportEvent};
use serde_json::{Value, json};

use crate::event::{self, EVENT_KIND, EventId, StoredEvent};

/// The highest number of events that the connection requests in one page. Many public relays do not
/// return more.
const PAGE_LIMIT: usize = 500;

/// The subscription that contains the first page and all later events.
const LIVE_SUBSCRIPTION: &str = "live";
/// The subscription that contains the second and later pages.
const PAGE_SUBSCRIPTION: &str = "page";

/// A request that a relay answers at once.
///
/// If a connection received nothing for some time, the application can send this message. If the
/// relay does not answer, the connection is broken. A [`RelayConnection`] ignores the answer.
///
/// The request asks for the events of a public key that has none.
pub const KEEPALIVE_MESSAGE: &str = r#"["REQ","keepalive",{"kinds":[31457],"authors":["0000000000000000000000000000000000000000000000000000000000000000"],"limit":1}]"#;

/// The result of a command or a relay message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayOutput {
    /// The messages that the application must send to the relay, in this order.
    pub messages: Vec<String>,
    /// The events that the application must pass to `otw`, in this order.
    pub events: Vec<TransportEvent>,
}

/// The subscription that contains the current page of a download.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DownloadPage {
    /// The page is the start of the live subscription.
    #[default]
    First,
    /// The page has its own subscription.
    Later,
}

impl DownloadPage {
    fn subscription(self) -> &'static str {
        match self {
            Self::First => LIVE_SUBSCRIPTION,
            Self::Later => PAGE_SUBSCRIPTION,
        }
    }
}

/// The progress of a download in pages.
#[derive(Debug, Default)]
struct Download {
    page: DownloadPage,
    /// All events that the download received.
    received_events: BTreeSet<EventId>,
    /// The lowest `created_at` in the pages.
    oldest: Option<Sequence>,
    /// The time at which the current page ends. The first page has no end.
    until: Option<Sequence>,
    /// The number of new events in the current page.
    new_event_count: usize,
}

/// The state of the connection to one relay.
///
/// The connection ignores requests for authentication from the relay (`AUTH`).
#[derive(Debug, Default)]
pub struct RelayConnection {
    signing_keys: BTreeMap<SpaceId, SigningKey>,
    spaces: Vec<SpaceId>,
    download: Option<Download>,
    /// The event in each slot, which a deletion request needs.
    stored_events: BTreeMap<(SpaceId, SlotId), (Sequence, EventId)>,
    /// The published events without an answer from the relay.
    published_events: BTreeMap<EventId, (SpaceId, SlotId, Sequence)>,
}

impl RelayConnection {
    /// Adds the key that signs the events for a space.
    ///
    /// Without the key, a `Publish` or `Remove` command for the space has no effect.
    pub fn add_signing_key(&mut self, key: SigningKey) {
        self.signing_keys.insert(key.space(), key);
    }

    /// Converts a command to relay messages.
    pub fn send_command(&mut self, command: TransportCommand) -> RelayOutput {
        let mut output = RelayOutput::default();
        match command {
            TransportCommand::Subscribe { spaces } => {
                self.spaces = spaces;
                self.download = Some(Download::default());
                output
                    .messages
                    .push(self.create_request(LIVE_SUBSCRIPTION, None));
            }
            TransportCommand::Publish {
                space,
                slot,
                sequence,
                blob,
            } => {
                if let Some(key) = self.signing_keys.get(&space) {
                    let (event_id, event) = event::create_blob_event(key, slot, sequence, &blob);
                    self.published_events
                        .insert(event_id, (space, slot, sequence));
                    output.messages.push(json!(["EVENT", event]).to_string());
                }
            }
            TransportCommand::Remove {
                space,
                slot,
                sequence,
            } => {
                let event = self.stored_events.get(&(space, slot));
                if let Some(key) = self.signing_keys.get(&space)
                    && let Some((_, event_id)) =
                        event.filter(|(stored_sequence, _)| *stored_sequence == sequence)
                {
                    let request = event::create_deletion_event(key, event_id, sequence);
                    output.messages.push(json!(["EVENT", request]).to_string());
                    self.stored_events.remove(&(space, slot));
                }
            }
        }
        output
    }

    /// Converts a relay message to events. A message that the connection does not know has no
    /// effect.
    pub fn receive_message(&mut self, message: &str) -> RelayOutput {
        let mut output = RelayOutput::default();
        let Ok(Value::Array(parts)) = serde_json::from_str(message) else {
            return output;
        };
        let text_at = |index: usize| parts.get(index).and_then(Value::as_str);
        match (text_at(0), text_at(1)) {
            (Some("EVENT"), Some(subscription)) => {
                if let Some(event) = parts.get(2).and_then(event::read_blob_event) {
                    output.events.extend(self.record_event(subscription, event));
                }
            }
            (Some("EOSE"), Some(subscription)) => self.finish_page(subscription, &mut output),
            (Some("OK"), Some(event_id)) => {
                let is_accepted = parts.get(2).and_then(Value::as_bool).unwrap_or(false);
                let reason = text_at(3).unwrap_or_default();
                output
                    .events
                    .extend(self.record_answer(event_id, is_accepted, reason));
            }
            // The relay does not report changes anymore, so the application must connect again.
            (Some("CLOSED"), Some(LIVE_SUBSCRIPTION | PAGE_SUBSCRIPTION)) => {
                output.events.push(TransportEvent::Disconnected);
            }
            _ => {}
        }
        output
    }

    fn record_event(&mut self, subscription: &str, event: StoredEvent) -> Option<TransportEvent> {
        if !self.spaces.contains(&event.space) {
            return None;
        }
        // An event that arrives in the live subscription during a later page is not in that page.
        if let Some(download) = &mut self.download
            && subscription == download.page.subscription()
        {
            if download.received_events.insert(event.id) {
                download.new_event_count += 1;
            }
            download.oldest = Some(
                download
                    .oldest
                    .map_or(event.sequence, |oldest| oldest.min(event.sequence)),
            );
        }
        let stored = self
            .stored_events
            .entry((event.space, event.slot))
            .or_insert((event.sequence, event.id));
        if stored.0 <= event.sequence {
            *stored = (event.sequence, event.id);
        }
        Some(TransportEvent::Received {
            space: event.space,
            blob: event.blob,
        })
    }

    /// Requests the next page, or reports that the download is complete.
    ///
    /// A page ends at the oldest time so far, so that it contains the other events with that time.
    /// If it contains no new event, the relay does not return more of them, and the next page ends
    /// one second earlier. The download is complete when that page has no new event either.
    fn finish_page(&mut self, subscription: &str, output: &mut RelayOutput) {
        let Some(download) = self
            .download
            .as_mut()
            .filter(|download| download.page.subscription() == subscription)
        else {
            return;
        };
        let has_new_events = download.new_event_count > 0;
        let until = if has_new_events {
            download.oldest
        } else {
            download
                .oldest
                .map(|Sequence(oldest)| Sequence(oldest.saturating_sub(1)))
        };
        // A relay that ignores `until` also ends here, because the oldest time does not change.
        if has_new_events || until != download.until {
            download.page = DownloadPage::Later;
            download.new_event_count = 0;
            download.until = until;
            output
                .messages
                .push(self.create_request(PAGE_SUBSCRIPTION, until));
            return;
        }
        if download.page == DownloadPage::Later {
            output
                .messages
                .push(json!(["CLOSE", PAGE_SUBSCRIPTION]).to_string());
        }
        self.download = None;
        output.events.extend(
            self.spaces
                .iter()
                .map(|space| TransportEvent::CaughtUp { space: *space }),
        );
    }

    fn record_answer(
        &mut self,
        event_id: &str,
        is_accepted: bool,
        reason: &str,
    ) -> Option<TransportEvent> {
        let event_id = EventId::parse(event_id)?;
        let (space, slot, sequence) = self.published_events.remove(&event_id)?;
        if is_accepted || reason.starts_with("duplicate:") {
            self.stored_events
                .insert((space, slot), (sequence, event_id));
            Some(TransportEvent::Stored {
                space,
                slot,
                sequence,
            })
        } else {
            Some(TransportEvent::Rejected {
                space,
                slot,
                sequence,
                reason: reason.to_owned(),
            })
        }
    }

    fn create_request(&self, subscription: &str, until: Option<Sequence>) -> String {
        let authors: Vec<String> = self
            .spaces
            .iter()
            .map(|space| hex::encode(space.0))
            .collect();
        let mut filter = json!({ "kinds": [EVENT_KIND], "authors": authors, "limit": PAGE_LIMIT });
        if let Some(Sequence(until)) = until {
            filter["until"] = json!(until);
        }
        json!(["REQ", subscription, filter]).to_string()
    }
}

#[cfg(test)]
mod tests {
    //! Devices synchronize through a scripted relay.

    use std::collections::BTreeMap;

    use otw::{
        Client, ConnectionId, Content, CopyId, Environment, ObjectId, SpaceAccess, SpaceId,
        SpaceSecret, StoredHead, TransportEvent,
    };
    use serde_json::{Value, json};

    use crate::relay_connection::{KEEPALIVE_MESSAGE, RelayConnection, RelayOutput};

    const CONNECTION: ConnectionId = ConnectionId(0);

    /// What the relay does with a new event.
    #[derive(Clone, Copy, Default)]
    enum PublishAnswer {
        #[default]
        Accept,
        Refuse,
    }

    /// A relay that stores events in memory and returns at most `page_limit` events for a request.
    struct ScriptedRelay {
        page_limit: usize,
        publish_answer: PublishAnswer,
        /// The addressable events, by public key and `d` tag.
        events: BTreeMap<(String, String), Value>,
        request_count: usize,
    }

    impl ScriptedRelay {
        fn new(page_limit: usize) -> Self {
            Self {
                page_limit,
                publish_answer: PublishAnswer::default(),
                events: BTreeMap::new(),
                request_count: 0,
            }
        }

        fn answer_message(&mut self, message: &str) -> Vec<String> {
            let message: Value = serde_json::from_str(message).unwrap();
            match message[0].as_str().unwrap() {
                "REQ" => self.answer_request(&message),
                "EVENT" => vec![self.store_event(&message[1])],
                "CLOSE" => Vec::new(),
                other => panic!("The relay does not know {other}."),
            }
        }

        fn answer_request(&mut self, message: &Value) -> Vec<String> {
            self.request_count += 1;
            let (subscription, filter) = (&message[1], &message[2]);
            let until = filter["until"].as_u64().unwrap_or(u64::MAX);
            let authors = filter["authors"].as_array().unwrap();
            let mut events: Vec<&Value> = self
                .events
                .values()
                .filter(|event| authors.contains(&event["pubkey"]))
                .filter(|event| event["created_at"].as_u64().unwrap() <= until)
                .collect();
            events.sort_by_key(|event| std::cmp::Reverse(event["created_at"].as_u64()));
            events
                .into_iter()
                .take(self.page_limit)
                .map(|event| json!(["EVENT", subscription, event]).to_string())
                .chain([json!(["EOSE", subscription]).to_string()])
                .collect()
        }

        fn store_event(&mut self, event: &Value) -> String {
            // The `nostr` crate checks the ID and the signature independently.
            nostr::prelude::Event::from_json(event.to_string())
                .unwrap()
                .verify()
                .unwrap();
            if let PublishAnswer::Refuse = self.publish_answer {
                return json!(["OK", event["id"], false, "blocked: no space"]).to_string();
            }
            let text_of = |value: &Value| value.as_str().unwrap().to_owned();
            if event["kind"] == 5 {
                let deleted_id = &event["tags"][0][1];
                self.events.retain(|_, stored| stored["id"] != *deleted_id);
            } else {
                let slot = (text_of(&event["pubkey"]), text_of(&event["tags"][0][1]));
                self.events.insert(slot, event.clone());
            }
            json!(["OK", event["id"], true, ""]).to_string()
        }
    }

    /// A device with one space.
    struct Device {
        client: Client,
        connection: RelayConnection,
        space: SpaceId,
        now: u64,
        random_byte_count: u64,
        rejections: usize,
    }

    impl Device {
        fn new() -> Self {
            let secret = SpaceSecret::from_bytes([1; 32]);
            let mut client = Client::default();
            client.add_space(SpaceAccess::Editor(secret.clone()), Vec::new());
            Self {
                client,
                connection: RelayConnection::default(),
                space: secret.derive_space_id(),
                now: 1_800_000_000,
                random_byte_count: 0,
                rejections: 0,
            }
        }

        fn change_client<Output>(
            &mut self,
            operation: impl FnOnce(&mut Client, &mut Environment) -> Output,
        ) -> Output {
            let random_byte_count = &mut self.random_byte_count;
            let mut environment = Environment {
                now: self.now,
                fill_random_bytes: &mut |bytes| {
                    *random_byte_count += 1;
                    bytes.fill(0);
                    let length = bytes.len().min(8);
                    bytes[..length].copy_from_slice(&random_byte_count.to_be_bytes()[8 - length..]);
                },
            };
            operation(&mut self.client, &mut environment)
        }

        fn create_objects(&mut self, count: usize) {
            for index in 0..count {
                // Three objects have the same time, so that a page can end between them.
                self.now += u64::from(index % 3 == 0);
                self.create_objects_at_once(1);
            }
        }

        /// Creates objects without a change of the time.
        fn create_objects_at_once(&mut self, count: usize) {
            let space = self.space;
            for _ in 0..count {
                let change = self.change_client(|client, environment| {
                    let object = ObjectId(environment.create_random_bytes());
                    client.create_object(space, object, CopyId(object.0), vec![7], environment)
                });
                self.client.confirm_storage(&change.unwrap());
            }
        }

        fn list_heads(&self) -> Vec<StoredHead> {
            self.client
                .list_copies(self.space)
                .map(|(copy, version)| StoredHead {
                    copy,
                    version: version.clone(),
                    blob: otw::Blob(Vec::new()),
                })
                .collect()
        }

        fn connect(&mut self, relay: &mut ScriptedRelay) {
            self.connection = RelayConnection::default();
            self.connection
                .add_signing_key(SpaceSecret::from_bytes([1; 32]).derive_signing_key());
            self.client.add_connection(CONNECTION);
            self.synchronize(relay);
        }

        /// Exchanges messages with the relay until neither side has a new one.
        fn synchronize(&mut self, relay: &mut ScriptedRelay) {
            loop {
                let commands = self.client.list_commands();
                if commands.is_empty() {
                    return;
                }
                for (_, command) in commands {
                    let output = self.connection.send_command(command);
                    self.process_output(output, relay);
                }
            }
        }

        fn process_output(&mut self, output: RelayOutput, relay: &mut ScriptedRelay) {
            for event in output.events {
                if let TransportEvent::Rejected { .. } = event {
                    self.rejections += 1;
                }
                let change = self.change_client(|client, environment| {
                    client.receive_event(CONNECTION, &event, environment)
                });
                if let Some(change) = change.unwrap() {
                    self.client.confirm_storage(&change);
                }
            }
            for message in output.messages {
                for answer in relay.answer_message(&message) {
                    let output = self.connection.receive_message(&answer);
                    self.process_output(output, relay);
                }
            }
        }
    }

    /// A download continues with further pages until a page has no new event.
    #[test]
    fn a_download_with_many_pages_is_complete() {
        let mut relay = ScriptedRelay::new(10);
        let mut writer = Device::new();
        writer.create_objects(95);
        writer.connect(&mut relay);
        assert!(writer.client.is_uploaded());
        assert_eq!(relay.events.len(), 95);

        let mut reader = Device::new();
        relay.request_count = 0;
        reader.connect(&mut relay);
        assert_eq!(reader.list_heads().len(), 95);
        assert!(reader.client.is_uploaded());
        assert!(relay.request_count > 9);
    }

    /// A relay cannot return the rest of a second that has more events than a page, but the
    /// download continues with the older events.
    #[test]
    fn a_download_continues_past_a_second_that_is_larger_than_a_page() {
        let mut relay = ScriptedRelay::new(10);
        let mut writer = Device::new();
        writer.create_objects(6);
        writer.now += 100;
        writer.create_objects_at_once(25);
        writer.connect(&mut relay);

        let mut reader = Device::new();
        reader.connect(&mut relay);
        // The reader receives the 6 older events and 10 of the 25 events with one time.
        assert_eq!(reader.list_heads().len(), 16);
    }

    /// One client spreads many writes over several seconds, so the download is complete.
    #[test]
    fn a_download_after_many_writes_in_one_second_is_complete() {
        let mut relay = ScriptedRelay::new(150);
        let mut writer = Device::new();
        writer.create_objects_at_once(400);
        writer.connect(&mut relay);

        let mut reader = Device::new();
        reader.connect(&mut relay);
        assert_eq!(reader.list_heads().len(), 400);
    }

    /// A download from an empty relay has one page.
    #[test]
    fn an_empty_relay_needs_one_request() {
        let mut relay = ScriptedRelay::new(500);
        Device::new().connect(&mut relay);
        assert_eq!(relay.request_count, 1);
    }

    /// A refused event is not sent again on the same connection.
    #[test]
    fn a_refused_event_is_sent_again_only_after_a_new_connection() {
        let mut relay = ScriptedRelay::new(500);
        relay.publish_answer = PublishAnswer::Refuse;
        let mut device = Device::new();
        device.create_objects(1);
        device.connect(&mut relay);
        device.synchronize(&mut relay);
        assert_eq!(device.rejections, 1);
        assert!(!device.client.is_uploaded());

        relay.publish_answer = PublishAnswer::Accept;
        device.connect(&mut relay);
        assert!(device.client.is_uploaded());
    }

    /// Each connection finds the difference again.
    #[test]
    fn a_relay_that_lost_its_data_receives_all_heads_again() {
        let mut relay = ScriptedRelay::new(500);
        let mut device = Device::new();
        device.create_objects(3);
        device.connect(&mut relay);
        relay.events.clear();
        device.connect(&mut relay);
        assert_eq!(relay.events.len(), 3);
    }

    /// The relay keeps one event for a copy after an edit.
    #[test]
    fn an_edit_from_another_device_removes_the_old_event() {
        let mut relay = ScriptedRelay::new(500);
        let (mut first, mut second) = (Device::new(), Device::new());
        // The two devices must not create the same identifiers.
        second.random_byte_count = 1_000;
        first.create_objects(1);
        first.connect(&mut relay);
        second.connect(&mut relay);

        let space = second.space;
        let copy = second.list_heads()[0].copy;
        let change = second
            .change_client(|client, environment| {
                client.edit_copy(space, copy, Content::Value(vec![8]), environment)
            })
            .unwrap();
        second.client.confirm_storage(&change);
        second.synchronize(&mut relay);
        assert_eq!(relay.events.len(), 1);
        first.connect(&mut relay);
        assert_eq!(
            first.list_heads()[0].version.content,
            Content::Value(vec![8])
        );
    }

    /// A relay that closes a subscription does not report changes anymore.
    #[test]
    fn a_closed_subscription_ends_the_connection() {
        let mut connection = RelayConnection::default();
        let output = connection.receive_message(r#"["CLOSED","live","error: overloaded"]"#);
        assert_eq!(output.events, [TransportEvent::Disconnected]);
    }

    /// The connection ignores messages that it does not know.
    #[test]
    fn unknown_messages_have_no_effect() {
        let mut connection = RelayConnection::default();
        for message in [
            r#"["AUTH","challenge"]"#,
            r#"["NOTICE","slow down"]"#,
            r#"["EVENT","live",{"kind":1}]"#,
            r#"["OK","not an ID",true,""]"#,
            "not JSON",
            "[]",
        ] {
            assert_eq!(connection.receive_message(message), RelayOutput::default());
        }
    }

    /// The keepalive message is a request that the relay answers at once.
    #[test]
    fn the_keepalive_request_has_one_answer() {
        let mut relay = ScriptedRelay::new(500);
        let answers = relay.answer_message(KEEPALIVE_MESSAGE);
        assert_eq!(answers.len(), 1);
        let output = RelayConnection::default().receive_message(&answers[0]);
        assert_eq!(output, RelayOutput::default());
    }
}
