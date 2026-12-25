//! Synchronization with other devices and people through relays.
//!
//! Contains [`ConnectedSession`] and the functions of [`WebBackend`] that save changes, exchange
//! messages with the relays and run the commands for pairing and sharing. The page has the
//! connections to the relays.

use std::time::Duration;

use btt_model::{CommandError, TripId};
use btt_sync::{
    ConnectionId, DeviceContent, Environment, Invitation, SavedTrip, Session, SessionChange,
    SyncError, SynchronizationStatus,
};
use serde_json::{Value, json};
use wasm_bindgen::prelude::wasm_bindgen;

use crate::host::Outgoing;
use crate::state::{WebBackend, channel_id, now_milliseconds, to_value};
use crate::storage::WebStorage;
use crate::{Arguments, Failure};

/// The session with the changes that the page has not saved yet.
#[derive(Default)]
pub(crate) struct ConnectedSession {
    session: Session,
    /// The number of changes since the start.
    change_count: u32,
    /// Each change that the page has not saved yet, with its number.
    unsaved_changes: Vec<(u32, SessionChange)>,
    /// The channel that receives the status after each change.
    watcher: Option<u32>,
    /// The status that the watcher received last.
    last_status: Option<SynchronizationStatus>,
}

/// Fills a buffer with random bytes from the browser.
fn fill_random_bytes(bytes: &mut [u8]) {
    // Without random bytes, the app would create keys that others can guess.
    getrandom::fill(bytes).expect("the browser has a random source");
}

#[wasm_bindgen]
extern "C" {
    /// Returns the milliseconds since the worker started.
    #[wasm_bindgen(js_namespace = performance, js_name = now)]
    fn read_performance_clock() -> f64;
}

/// Returns the time of the upload clock. A change of the system time has no effect on it.
fn read_upload_clock() -> Duration {
    Duration::try_from_secs_f64(read_performance_clock() / 1000.0).unwrap_or_default()
}

/// Reads a link that another device or person created.
fn parse_invitation(arguments: &Arguments) -> Result<Invitation, Failure> {
    let link: String = arguments.get("link")?;
    Ok(Invitation::from_text(&link).map_err(|_| CommandError::InvalidInvitation)?)
}

impl ConnectedSession {
    /// Opens the session from the saved heads, and updates the saved trips from it.
    pub(crate) fn open(storage: &mut WebStorage) -> Self {
        let session = Session::restore(storage.synchronization.clone(), storage.heads.clone());
        storage.apply_change(&session.list_restored_objects());
        Self {
            session,
            ..Self::default()
        }
    }

    /// Returns the number of changes since the start.
    pub(crate) fn change_count(&self) -> u32 {
        self.change_count
    }
}

impl WebBackend {
    /// Performs an action and records its change in the stored state. The relays receive the change
    /// after the page has saved the state. Returns the change.
    pub(crate) fn change(
        &self,
        action: impl FnOnce(&mut Session, &mut Environment) -> Result<SessionChange, SyncError>,
    ) -> Result<SessionChange, CommandError> {
        let mut random_source = fill_random_bytes;
        let mut environment = Environment {
            now: now_milliseconds() / 1000,
            fill_random_bytes: &mut random_source,
        };
        let mut connected_session = self.connected_session.borrow_mut();
        let change = action(&mut connected_session.session, &mut environment)?;
        if !change.is_empty() {
            self.storage.borrow_mut().apply_change(&change);
            self.state_changed.set(true);
            connected_session.change_count += 1;
            let number = connected_session.change_count;
            connected_session
                .unsaved_changes
                .push((number, change.clone()));
        }
        self.send_messages(&mut connected_session);
        self.send_status(&mut connected_session, !change.is_empty());
        Ok(change)
    }

    /// Performs an action that does not change an open trip, and saves its change.
    pub(crate) fn save(
        &self,
        action: impl FnOnce(&mut Session, &mut Environment) -> Result<SessionChange, SyncError>,
    ) -> Result<(), CommandError> {
        self.change(action).map(|_| ())
    }

    /// Gives the messages of the session to the page, and sets the timer for the next one.
    fn send_messages(&self, connected_session: &mut ConnectedSession) {
        let clock = read_upload_clock();
        for (relay, message) in connected_session.session.take_messages(clock) {
            self.host.send_relay_message(relay, &message);
        }
        let delay = connected_session.session.next_timer_time().map(|time| {
            // The delay is rounded up, so that the timer does not end before its time.
            let milliseconds = time.saturating_sub(clock).as_micros().div_ceil(1000);
            u32::try_from(milliseconds).unwrap_or(u32::MAX)
        });
        self.host.set_session_timer(delay);
    }

    /// Sends the delayed uploads that are due, and sends the status if a trip became overdue.
    pub(crate) fn run_session_timer(&self) {
        let mut connected_session = self.connected_session.borrow_mut();
        self.send_messages(&mut connected_session);
        self.send_status(&mut connected_session, false);
    }

    /// Sends the status to the watcher if it changed. `always` also sends an equal status, because
    /// the watcher then reads the trip list again.
    fn send_status(&self, connected_session: &mut ConnectedSession, always: bool) {
        let Some(watcher) = connected_session.watcher else {
            return;
        };
        let status = connected_session.session.describe_status();
        if !always && connected_session.last_status.as_ref() == Some(&status) {
            return;
        }
        if let Ok(json) = serde_json::to_string(&status) {
            // The queue only closes when the module shuts down.
            let _ = self.host.outbox().unbounded_send(Outgoing::Channel {
                channel_id: watcher,
                json,
            });
        }
        connected_session.last_status = Some(status);
    }

    /// Returns whether the page must connect to the relays.
    pub(crate) fn needs_relays(&self) -> bool {
        self.connected_session.borrow().session.needs_relays()
    }

    /// Registers an open connection to a relay.
    pub(crate) fn open_relay(&self, relay: ConnectionId) {
        let mut connected_session = self.connected_session.borrow_mut();
        connected_session.session.open_relay(relay);
        self.send_messages(&mut connected_session);
        self.send_status(&mut connected_session, false);
    }

    /// Removes a closed connection to a relay.
    pub(crate) fn close_relay(&self, relay: ConnectionId) {
        let mut connected_session = self.connected_session.borrow_mut();
        connected_session.session.close_relay(relay);
        self.send_messages(&mut connected_session);
        self.send_status(&mut connected_session, false);
    }

    /// Processes a message from a relay. Returns whether the connection must close.
    pub(crate) fn receive_relay_message(&self, relay: ConnectionId, message: &str) -> bool {
        let mut messages = Vec::new();
        let mut is_closed = false;
        let result = self.change_trips(|session, environment| {
            let answer = session.receive_message(relay, message, read_upload_clock(), environment);
            messages = answer.messages;
            is_closed = answer.is_closed;
            Ok(answer.change)
        });
        if let Err(error) = result {
            tracing::error!(%error, "could not process a message from a relay");
        }
        for message in messages {
            self.host.send_relay_message(relay, &message);
        }
        self.save_changed_state();
        is_closed
    }

    /// Records that the page saved all changes up to this number.
    pub(crate) fn confirm_state(&self, change_count: u32) {
        let mut connected_session = self.connected_session.borrow_mut();
        let changes = std::mem::take(&mut connected_session.unsaved_changes);
        for (number, change) in changes {
            if number <= change_count {
                connected_session.session.confirm_storage(&change);
            } else {
                connected_session.unsaved_changes.push((number, change));
            }
        }
        self.send_messages(&mut connected_session);
        self.send_status(&mut connected_session, false);
    }

    /// Runs a command for pairing or sharing, or returns `None` for another command.
    pub(crate) fn run_synchronization_command(
        &self,
        command: &str,
        arguments: &Arguments,
    ) -> Option<Result<Value, Failure>> {
        Some(match command {
            "watch_synchronization" => self.watch_synchronization(arguments),
            "flush_uploads" => {
                let mut connected_session = self.connected_session.borrow_mut();
                connected_session.session.flush_uploads();
                self.send_messages(&mut connected_session);
                Ok(Value::Null)
            }
            "set_editor_name" => arguments.get("name").and_then(|name| {
                self.save(|session, environment| session.set_editor_name(name, environment))?;
                Ok(Value::Null)
            }),
            "unpair_device" => arguments.get("deviceId").and_then(|device_id| {
                self.change_trips(|session, environment| {
                    session.unpair_device(device_id, environment)
                })?;
                Ok(Value::Null)
            }),
            "web_prepare_pairing_link" => self.prepare_pairing_link(),
            "create_pairing_link" => self.create_pairing_link(arguments),
            "create_trip_link" => self.create_trip_link(arguments),
            "read_invitation" => {
                parse_invitation(arguments).and_then(|invitation| to_value(&invitation.kind()))
            }
            "accept_invitation" => self.accept_invitation(arguments),
            "delete_trip_for_everyone" => arguments.get("tripId").and_then(|trip_id| {
                self.change_trips(|session, environment| {
                    session.delete_trip_for_everyone(trip_id, environment)
                })?;
                Ok(Value::Null)
            }),
            "stop_sharing_trip" => arguments.get("tripId").and_then(|trip_id| {
                self.change_trips(|session, environment| {
                    session.stop_sharing_trip(trip_id, environment)
                })?;
                Ok(Value::Null)
            }),
            "copy_trip" => self.copy_trip(arguments),
            _ => return None,
        })
    }

    /// Sends the status to a channel now and after each change.
    fn watch_synchronization(&self, arguments: &Arguments) -> Result<Value, Failure> {
        let watcher = channel_id(arguments, "events")?;
        let mut connected_session = self.connected_session.borrow_mut();
        connected_session.watcher = Some(watcher);
        // The timer for the status must run also if no relay is reachable.
        self.send_messages(&mut connected_session);
        self.send_status(&mut connected_session, true);
        Ok(Value::Null)
    }

    /// Returns the link that pairs another device, without a start of the synchronization.
    fn prepare_pairing_link(&self) -> Result<Value, Failure> {
        let mut invitation = None;
        self.save(|session, environment| {
            let (prepared, change) = session.prepare_pairing(environment)?;
            invitation = prepared;
            Ok(change)
        })?;
        Ok(json!(invitation.map(|invitation| invitation.to_link())))
    }

    /// Starts the synchronization of all trips and travellers, and returns the link that pairs
    /// another device. A later call changes the name of this device and returns the same link.
    fn create_pairing_link(&self, arguments: &Arguments) -> Result<Value, Failure> {
        let device_name: String = arguments.get("deviceName")?;
        let (trips, travellers) = {
            let storage = self.storage.borrow();
            (storage.list_saved_trips(), storage.travellers().to_vec())
        };
        let content = DeviceContent {
            name: &device_name,
            trips: &trips,
            travellers: &travellers,
        };
        let mut link = String::new();
        self.change_trips(|session, environment| {
            let change = session.synchronize_everything(&content, environment)?;
            if let Some(invitation) = session.find_pairing_invitation() {
                link = invitation.to_link();
            }
            Ok(change)
        })?;
        Ok(json!(link))
    }

    /// Returns a stored trip with the time of its last change.
    fn find_saved_trip(&self, trip_id: TripId) -> Result<SavedTrip, CommandError> {
        self.storage
            .borrow()
            .list_saved_trips()
            .into_iter()
            .find(|saved| saved.trip.id == trip_id)
            .ok_or(CommandError::TripNotFound(trip_id))
    }

    /// Shares a trip and returns the link for the receiver.
    fn create_trip_link(&self, arguments: &Arguments) -> Result<Value, Failure> {
        let saved = self.find_saved_trip(arguments.get("tripId")?)?;
        let right = arguments.get("right")?;
        let mut link = String::new();
        self.change_trips(|session, environment| {
            let (invitation, change) = session.share_trip(&saved, right, environment)?;
            link = invitation.to_link();
            Ok(change)
        })?;
        Ok(json!(link))
    }

    /// Pairs the device or opens a shared trip. The trips arrive later. The name of the device has
    /// no effect for a shared trip.
    fn accept_invitation(&self, arguments: &Arguments) -> Result<Value, Failure> {
        let invitation = parse_invitation(arguments)?;
        let device_name: String = arguments.get("deviceName")?;
        let (trips, travellers) = {
            let storage = self.storage.borrow();
            (storage.list_saved_trips(), storage.travellers().to_vec())
        };
        let content = DeviceContent {
            name: &device_name,
            trips: &trips,
            travellers: &travellers,
        };
        self.change_trips(|session, environment| {
            session.accept_invitation(invitation, &content, environment)
        })?;
        Ok(Value::Null)
    }

    /// Saves a private copy of a trip and returns it.
    fn copy_trip(&self, arguments: &Arguments) -> Result<Value, Failure> {
        let mut trip = self.find_saved_trip(arguments.get("tripId")?)?.trip;
        trip.id = TripId::new_v7();
        self.save_trip(&trip)?;
        to_value(&trip)
    }
}
