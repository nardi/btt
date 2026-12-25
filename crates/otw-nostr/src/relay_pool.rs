//! The upload queue for a group of relays.
//!
//! Contains [`RelayPool`], which has a [`RelayConnection`] for each open relay and delays the
//! uploads, so that a relay does not refuse them for their rate. An application sends many versions
//! of a blob while the user types, and public relays accept only a limited number of events. The
//! pool has no timer and no clock. The application passes the current time to it, and asks it when
//! it must send the next message.
//!
//! All times are a [`Duration`] since a point that the application selects. It must use the same
//! point in all calls, and the time must not decrease.

use std::collections::BTreeMap;
use std::time::Duration;

use otw::{ConnectionId, Sequence, SigningKey, SlotId, SpaceId, TransportCommand, TransportEvent};

use crate::relay_connection::{RelayConnection, RelayOutput};

/// An upload waits until its slot did not change for this time.
pub const QUIET_PERIOD: Duration = Duration::from_secs(3);

/// The longest time that changes of a slot can delay its upload.
pub const LONGEST_UPLOAD_DELAY: Duration = Duration::from_secs(15);

/// The highest number of uploads in one minute to one relay.
pub const UPLOADS_PER_MINUTE: u32 = 60;

/// The number of uploads that one relay receives without a wait after a pause in the uploads.
pub const UPLOAD_BURST: u32 = 20;

/// The pause after the first refusal for the rate. Each further refusal doubles it.
const SHORTEST_PAUSE: Duration = Duration::from_mins(1);

/// The longest pause after a refusal for the rate.
const LONGEST_PAUSE: Duration = Duration::from_mins(10);

/// The increase of the rate, in uploads per minute, after each upload that a relay stored.
const RATE_STEP: u32 = 2;

/// The start of the reason for a refusal for the rate. Relays use `rate-limited:`, as NIP-01
/// defines, and also `rate-limit`.
const RATE_REFUSAL: &str = "rate-limit";

/// When an upload can leave the queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum UploadPriority {
    /// The upload has no quiet period, and it goes before the delayed uploads.
    Immediate,
    /// The upload waits for the quiet period of its slot.
    #[default]
    AfterQuietPeriod,
}

/// The two kinds of events that count for the rate of a relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum UploadKind {
    Publish,
    Remove,
}

/// The queue keeps one command for each slot and kind.
type UploadKey = (SpaceId, SlotId, UploadKind);

/// A command that waits in the queue, or for the answer of the relay.
#[derive(Debug)]
struct QueuedUpload {
    command: TransportCommand,
    priority: UploadPriority,
    /// The time at which the first version of the slot entered the queue.
    queued_at: Duration,
    /// The time at which the newest version of the slot entered the queue.
    changed_at: Duration,
    /// Whether [`RelayPool::flush`] ended the quiet period.
    is_flushed: bool,
}

impl QueuedUpload {
    /// Returns the time from which the rate alone delays the upload.
    fn ready_at(&self) -> Duration {
        let is_removal = matches!(self.command, TransportCommand::Remove { .. });
        if self.priority == UploadPriority::Immediate || self.is_flushed || is_removal {
            Duration::ZERO
        } else {
            (self.changed_at + QUIET_PERIOD).min(self.queued_at + LONGEST_UPLOAD_DELAY)
        }
    }
}

/// The rate of the uploads to one relay, as a token bucket with [`UPLOAD_BURST`] tokens.
#[derive(Debug)]
struct RateLimit {
    uploads_per_minute: u32,
    /// The time at which the bucket is full again.
    full_at: Duration,
    paused_until: Duration,
    /// The length of the pause after the next refusal.
    next_pause: Duration,
}

impl Default for RateLimit {
    fn default() -> Self {
        Self {
            uploads_per_minute: UPLOADS_PER_MINUTE,
            full_at: Duration::ZERO,
            paused_until: Duration::ZERO,
            next_pause: SHORTEST_PAUSE,
        }
    }
}

impl RateLimit {
    /// Returns the time that the bucket needs for one token.
    fn interval(&self) -> Duration {
        Duration::from_mins(1) / self.uploads_per_minute
    }

    /// Returns the time from which the next upload is permitted.
    fn allowed_at(&self) -> Duration {
        let burst_time = self.interval() * (UPLOAD_BURST - 1);
        self.full_at
            .saturating_sub(burst_time)
            .max(self.paused_until)
    }

    fn record_upload(&mut self, now: Duration) {
        self.full_at = self.full_at.max(now) + self.interval();
    }

    /// Halves the rate and pauses the uploads. The relay can refuse several uploads that were on
    /// their way, so a refusal during a pause has no further effect.
    fn record_refusal(&mut self, now: Duration) {
        if now < self.paused_until {
            return;
        }
        self.uploads_per_minute = (self.uploads_per_minute / 2).max(1);
        self.paused_until = now + self.next_pause;
        self.next_pause = (self.next_pause * 2).min(LONGEST_PAUSE);
        // The bucket has one token at the end of the pause, so there is no burst.
        self.full_at = self.paused_until + self.interval() * (UPLOAD_BURST - 1);
    }

    fn record_success(&mut self, now: Duration) {
        self.uploads_per_minute = (self.uploads_per_minute + RATE_STEP).min(UPLOADS_PER_MINUTE);
        if now >= self.paused_until {
            self.next_pause = SHORTEST_PAUSE;
        }
    }
}

/// An open connection with its queue.
#[derive(Debug, Default)]
struct PooledRelay {
    connection: RelayConnection,
    queue: BTreeMap<UploadKey, QueuedUpload>,
    /// The published uploads without an answer, so that a refused one can enter the queue again.
    unanswered: BTreeMap<(SpaceId, SlotId, Sequence), QueuedUpload>,
    /// Messages that have no delay.
    ready_messages: Vec<String>,
}

impl PooledRelay {
    /// Returns the key of the next upload that is ready at `now`.
    fn find_next_upload(&self, now: Duration) -> Option<UploadKey> {
        self.queue
            .iter()
            .filter(|(_, upload)| upload.ready_at() <= now)
            .min_by_key(|(key, upload)| (upload.priority, upload.queued_at, **key))
            .map(|(key, _)| *key)
    }
}

/// The connections to a group of relays, with an upload queue for each relay.
///
/// A queue keeps only the newest version of a slot. A closed connection drops its queue, because a
/// new connection receives all commands again. The rate of a relay stays the same after it connects
/// again.
///
/// If a relay refuses a deletion request for the rate, the pool does not send it again on this
/// connection.
#[derive(Debug, Default)]
pub struct RelayPool {
    relays: BTreeMap<ConnectionId, PooledRelay>,
    rate_limits: BTreeMap<ConnectionId, RateLimit>,
}

impl RelayPool {
    /// Adds an open connection to a relay.
    pub fn open_relay(&mut self, relay: ConnectionId) {
        self.relays.insert(relay, PooledRelay::default());
        self.rate_limits.entry(relay).or_default();
    }

    /// Removes a closed connection to a relay, together with its queue.
    pub fn close_relay(&mut self, relay: ConnectionId) {
        self.relays.remove(&relay);
    }

    /// Lists the relays with an open connection.
    pub fn list_relays(&self) -> impl Iterator<Item = ConnectionId> {
        self.relays.keys().copied()
    }

    /// Adds the key that signs the events for a space.
    pub fn add_signing_key(&mut self, relay: ConnectionId, key: SigningKey) {
        if let Some(pooled) = self.relays.get_mut(&relay) {
            pooled.connection.add_signing_key(key);
        }
    }

    /// Adds a command to the queue of a relay. A subscription has no delay. A removal has no quiet
    /// period, because it follows a stored upload, and it does not go before other uploads.
    pub fn enqueue(
        &mut self,
        relay: ConnectionId,
        command: TransportCommand,
        priority: UploadPriority,
        now: Duration,
    ) {
        let Some(pooled) = self.relays.get_mut(&relay) else {
            return;
        };
        let key = match &command {
            TransportCommand::Subscribe { .. } => {
                let output = pooled.connection.send_command(command);
                pooled.ready_messages.extend(output.messages);
                return;
            }
            TransportCommand::Publish { space, slot, .. } => (*space, *slot, UploadKind::Publish),
            TransportCommand::Remove { space, slot, .. } => (*space, *slot, UploadKind::Remove),
        };
        let replaced = pooled.queue.remove(&key);
        let upload = QueuedUpload {
            command,
            priority,
            queued_at: replaced.map_or(now, |upload| upload.queued_at),
            changed_at: now,
            is_flushed: false,
        };
        pooled.queue.insert(key, upload);
    }

    /// Converts a relay message to events, as [`RelayConnection::receive_message`] does.
    ///
    /// A refusal for the rate is not in the events. The pool puts the upload in the queue again and
    /// pauses the uploads to the relay.
    pub fn receive_message(
        &mut self,
        relay: ConnectionId,
        message: &str,
        now: Duration,
    ) -> RelayOutput {
        let (Some(pooled), Some(rate_limit)) = (
            self.relays.get_mut(&relay),
            self.rate_limits.get_mut(&relay),
        ) else {
            return RelayOutput::default();
        };
        let mut output = pooled.connection.receive_message(message);
        output.events.retain(|event| match event {
            TransportEvent::Stored {
                space,
                slot,
                sequence,
            } => {
                pooled.unanswered.remove(&(*space, *slot, *sequence));
                rate_limit.record_success(now);
                true
            }
            TransportEvent::Rejected {
                space,
                slot,
                sequence,
                reason,
            } => {
                let upload = pooled.unanswered.remove(&(*space, *slot, *sequence));
                if !reason.starts_with(RATE_REFUSAL) {
                    return true;
                }
                rate_limit.record_refusal(now);
                if let Some(upload) = upload {
                    // A newer version of the slot can be in the queue already.
                    pooled
                        .queue
                        .entry((*space, *slot, UploadKind::Publish))
                        .or_insert(upload);
                }
                false
            }
            _ => true,
        });
        output
    }

    /// Returns the messages that the application must send now, with the relay for each message.
    pub fn take_messages(&mut self, now: Duration) -> Vec<(ConnectionId, String)> {
        let mut messages = Vec::new();
        for (&relay, pooled) in &mut self.relays {
            let rate_limit = self.rate_limits.entry(relay).or_default();
            messages.extend(
                pooled
                    .ready_messages
                    .drain(..)
                    .map(|message| (relay, message)),
            );
            while rate_limit.allowed_at() <= now
                && let Some(key) = pooled.find_next_upload(now)
                && let Some(upload) = pooled.queue.remove(&key)
            {
                let output = pooled.connection.send_command(upload.command.clone());
                // A removal of an event that the connection does not know has no message, and
                // neither has an upload without a signing key.
                if output.messages.is_empty() {
                    continue;
                }
                rate_limit.record_upload(now);
                messages.extend(output.messages.into_iter().map(|message| (relay, message)));
                if let TransportCommand::Publish {
                    space,
                    slot,
                    sequence,
                    ..
                } = upload.command
                {
                    pooled.unanswered.insert((space, slot, sequence), upload);
                }
            }
        }
        messages
    }

    /// Returns the time at which [`RelayPool::take_messages`] has the next message, or `None` if
    /// no message waits. The time can be in the past.
    pub fn next_send_time(&self) -> Option<Duration> {
        self.relays
            .iter()
            .filter_map(|(relay, pooled)| {
                if !pooled.ready_messages.is_empty() {
                    return Some(Duration::ZERO);
                }
                let ready_at = pooled.queue.values().map(QueuedUpload::ready_at).min()?;
                let allowed_at = self
                    .rate_limits
                    .get(relay)
                    .map_or(Duration::ZERO, RateLimit::allowed_at);
                Some(ready_at.max(allowed_at))
            })
            .min()
    }

    /// Ends the quiet periods of all queued uploads. The rate of each relay still applies.
    pub fn flush(&mut self) {
        for pooled in self.relays.values_mut() {
            for upload in pooled.queue.values_mut() {
                upload.is_flushed = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! A [`RelayPool`] receives uploads, and the test sets the time.

    use std::time::Duration;

    use otw::{
        Blob, ConnectionId, Sequence, SlotId, SpaceId, SpaceSecret, TransportCommand,
        TransportEvent,
    };
    use serde_json::{Value, json};

    use crate::relay_pool::{
        LONGEST_UPLOAD_DELAY, QUIET_PERIOD, RelayPool, UPLOAD_BURST, UPLOADS_PER_MINUTE,
        UploadPriority,
    };

    const RELAY: ConnectionId = ConnectionId(0);

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    /// Creates a pool with one open relay that can sign for the space of [`publish`].
    fn open_pool() -> (RelayPool, SpaceId) {
        let key = SpaceSecret::from_bytes([1; 32]).derive_signing_key();
        let space = key.space();
        let mut pool = RelayPool::default();
        pool.open_relay(RELAY);
        pool.add_signing_key(RELAY, key);
        (pool, space)
    }

    fn publish(space: SpaceId, slot: u64, sequence: u64) -> TransportCommand {
        TransportCommand::Publish {
            space,
            slot: SlotId(slot),
            sequence: Sequence(sequence),
            blob: Blob(vec![1]),
        }
    }

    /// Returns the events in the messages that the pool sends at `now`.
    fn take_events(pool: &mut RelayPool, now: Duration) -> Vec<Value> {
        pool.take_messages(now)
            .into_iter()
            .map(|(_, message)| {
                let message: Value = serde_json::from_str(&message).unwrap();
                message[1].clone()
            })
            .collect()
    }

    fn answer(
        pool: &mut RelayPool,
        event: &Value,
        reason: &str,
        now: Duration,
    ) -> Vec<TransportEvent> {
        let message = json!(["OK", event["id"], reason.is_empty(), reason]).to_string();
        pool.receive_message(RELAY, &message, now).events
    }

    /// Only the newest version of a slot is sent, after the slot did not change for some time.
    #[test]
    fn an_upload_waits_until_its_slot_is_quiet() {
        let (mut pool, space) = open_pool();
        let priority = UploadPriority::AfterQuietPeriod;
        pool.enqueue(RELAY, publish(space, 1, 10), priority, seconds(0));
        pool.enqueue(RELAY, publish(space, 1, 11), priority, seconds(2));
        assert_eq!(pool.next_send_time(), Some(seconds(2) + QUIET_PERIOD));
        assert_eq!(take_events(&mut pool, seconds(4)), Vec::<Value>::new());
        let events = take_events(&mut pool, seconds(5));
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["created_at"], 11);
        assert_eq!(pool.next_send_time(), None);
    }

    /// Continuous changes cannot delay an upload forever.
    #[test]
    fn a_slot_that_changes_all_the_time_is_sent() {
        let (mut pool, space) = open_pool();
        let priority = UploadPriority::AfterQuietPeriod;
        for time in 0..LONGEST_UPLOAD_DELAY.as_secs() {
            pool.enqueue(RELAY, publish(space, 1, time), priority, seconds(time));
            assert_eq!(take_events(&mut pool, seconds(time)), Vec::<Value>::new());
        }
        assert_eq!(take_events(&mut pool, LONGEST_UPLOAD_DELAY).len(), 1);
    }

    /// An immediate upload does not wait, and it goes before the other uploads.
    #[test]
    fn an_immediate_upload_goes_first() {
        let (mut pool, space) = open_pool();
        let delayed = UploadPriority::AfterQuietPeriod;
        pool.enqueue(RELAY, publish(space, 1, 10), delayed, seconds(0));
        pool.enqueue(
            RELAY,
            publish(space, 2, 20),
            UploadPriority::Immediate,
            seconds(9),
        );
        let events = take_events(&mut pool, seconds(9));
        assert_eq!(events[0]["created_at"], 20);
        assert_eq!(events[1]["created_at"], 10);
    }

    /// A relay receives a burst of uploads and then one upload for each second.
    #[test]
    fn the_rate_delays_uploads_after_the_burst() {
        let (mut pool, space) = open_pool();
        for slot in 0..u64::from(UPLOAD_BURST) + 2 {
            pool.enqueue(
                RELAY,
                publish(space, slot, 1),
                UploadPriority::Immediate,
                seconds(0),
            );
        }
        assert_eq!(
            take_events(&mut pool, seconds(0)).len(),
            UPLOAD_BURST as usize
        );
        let interval = seconds(60) / UPLOADS_PER_MINUTE;
        assert_eq!(pool.next_send_time(), Some(interval));
        assert_eq!(take_events(&mut pool, interval).len(), 1);
        assert_eq!(take_events(&mut pool, interval * 2).len(), 1);
    }

    /// The pool sends a refused upload again, with longer pauses while the relay refuses.
    #[test]
    fn a_refusal_for_the_rate_pauses_the_uploads() {
        let (mut pool, space) = open_pool();
        let priority = UploadPriority::Immediate;
        pool.enqueue(RELAY, publish(space, 1, 10), priority, seconds(0));
        let sent = take_events(&mut pool, seconds(0));
        assert_eq!(
            answer(&mut pool, &sent[0], "rate-limited: slow", seconds(1)),
            []
        );
        assert_eq!(pool.next_send_time(), Some(seconds(61)));
        assert_eq!(take_events(&mut pool, seconds(60)), Vec::<Value>::new());

        let sent = take_events(&mut pool, seconds(61));
        assert_eq!(sent.len(), 1);
        assert_eq!(answer(&mut pool, &sent[0], "rate-limit", seconds(61)), []);
        assert_eq!(pool.next_send_time(), Some(seconds(181)));

        let sent = take_events(&mut pool, seconds(181));
        let events = answer(&mut pool, &sent[0], "", seconds(181));
        assert!(matches!(events[..], [TransportEvent::Stored { .. }]));
        assert_eq!(pool.next_send_time(), None);
    }

    /// The application receives a refusal that is not for the rate.
    #[test]
    fn another_refusal_is_an_event() {
        let (mut pool, space) = open_pool();
        let priority = UploadPriority::Immediate;
        pool.enqueue(RELAY, publish(space, 1, 10), priority, seconds(0));
        let sent = take_events(&mut pool, seconds(0));
        let events = answer(&mut pool, &sent[0], "blocked: no", seconds(0));
        assert!(matches!(events[..], [TransportEvent::Rejected { .. }]));
        assert_eq!(pool.next_send_time(), None);
    }

    /// A flush sends the queued uploads before the end of their quiet period.
    #[test]
    fn a_flush_ends_the_quiet_periods() {
        let (mut pool, space) = open_pool();
        let priority = UploadPriority::AfterQuietPeriod;
        pool.enqueue(RELAY, publish(space, 1, 10), priority, seconds(0));
        pool.flush();
        assert_eq!(take_events(&mut pool, seconds(0)).len(), 1);
    }

    /// A subscription has no delay, and a closed relay has no queue.
    #[test]
    fn only_open_relays_receive_messages() {
        let (mut pool, space) = open_pool();
        let subscribe = TransportCommand::Subscribe {
            spaces: vec![space],
        };
        pool.enqueue(RELAY, subscribe, UploadPriority::default(), seconds(0));
        assert_eq!(pool.next_send_time(), Some(Duration::ZERO));
        assert_eq!(pool.take_messages(seconds(0)).len(), 1);
        assert_eq!(pool.list_relays().collect::<Vec<_>>(), [RELAY]);

        let priority = UploadPriority::Immediate;
        pool.enqueue(RELAY, publish(space, 1, 10), priority, seconds(0));
        pool.close_relay(RELAY);
        assert_eq!(pool.next_send_time(), None);
        assert_eq!(pool.list_relays().next(), None);
    }
}
