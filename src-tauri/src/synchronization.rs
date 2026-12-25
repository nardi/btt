//! Synchronization with other devices and people through relays.
//!
//! Contains [`Synchronizer`], which saves all changes of trips and travellers, the tasks that are
//! connected to the relays, and the commands for pairing and sharing.

// Tauri passes `State` and other arguments by value, which the command signatures must match.
#![allow(clippy::needless_pass_by_value)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use btt_model::{CommandError, Trip, TripId};
use btt_storage::{Storage, StorageError};
use btt_sync::{
    ConnectionId, DeviceContent, DeviceId, Environment, Invitation, InvitationKind,
    KEEPALIVE_MESSAGE, RELAY_URLS, SavedTrip, Session, SessionChange, ShareRight, SyncError,
    SynchronizationStatus,
};
use futures_util::{SinkExt, StreamExt};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{self, Message};
use uuid::Uuid;

use crate::state::AppState;

/// Environment variable that replaces the relay list, for development. It contains addresses with
/// commas between them.
const RELAY_URLS_VARIABLE: &str = "BTT_RELAY_URLS";

/// The time until the app tests a connection that receives nothing. After the same time without an
/// answer, the app closes the connection.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);

/// The time before the first attempt to connect again. Each failure doubles it.
const SHORTEST_RECONNECT_DELAY: Duration = Duration::from_secs(1);

/// The longest time between two attempts to connect.
const LONGEST_RECONNECT_DELAY: Duration = Duration::from_mins(5);

/// Saves all changes of trips and travellers, and gives their messages to the relay connections.
pub struct Synchronizer {
    storage: Arc<Storage>,
    connected_session: Mutex<ConnectedSession>,
    /// Whether the app must be connected to the relays.
    needs_relays: watch::Sender<bool>,
}

/// The session with its connections to the relays and to the frontend.
struct ConnectedSession {
    session: Session,
    /// The queue to each relay. If a queue is dropped, the connection closes.
    relays: BTreeMap<ConnectionId, mpsc::UnboundedSender<String>>,
    /// Receives the status after each change.
    watcher: Option<Channel<SynchronizationStatus>>,
    /// The status that the watcher received last.
    last_status: Option<SynchronizationStatus>,
    /// The point from which the upload clock of the session counts.
    started_at: Instant,
    /// The time at which the session has a message to send or a changed status.
    next_timer: watch::Sender<Option<Instant>>,
}

/// Fills a buffer with random bytes from the operating system.
fn fill_random_bytes(bytes: &mut [u8]) {
    // Without random bytes, the app would create keys that others can guess.
    getrandom::fill(bytes).expect("the operating system has a random source");
}

/// Returns the time in seconds since the Unix epoch.
fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Creates the session from the saved heads.
fn restore_session(storage: &Storage) -> Result<Session, StorageError> {
    let session = Session::restore(storage.synchronization_settings()?, storage.list_heads()?);
    storage.apply_change(&session.list_restored_objects())?;
    Ok(session)
}

impl Synchronizer {
    /// Opens the saved session. If this fails, the app starts without synchronization, and the
    /// trips stay available.
    pub fn open(storage: Arc<Storage>) -> Self {
        let session = restore_session(&storage).unwrap_or_else(|error| {
            tracing::error!(%error, "could not read the synchronization data");
            Session::default()
        });
        let (needs_relays, _) = watch::channel(session.needs_relays());
        Self {
            storage,
            connected_session: Mutex::new(ConnectedSession {
                session,
                relays: BTreeMap::new(),
                watcher: None,
                last_status: None,
                started_at: Instant::now(),
                next_timer: watch::channel(None).0,
            }),
            needs_relays,
        }
    }

    /// Locks the session. [`Synchronizer::change`] replaces the session after a failure, so a
    /// poisoned lock is still consistent.
    fn connected_session(&self) -> MutexGuard<'_, ConnectedSession> {
        self.connected_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Performs an action, saves its change in one transaction and sends the result to the relays.
    /// Returns the answer of the action and the change.
    ///
    /// # Errors
    ///
    /// Returns an error when the action or the storage fails. Nothing is saved then.
    pub fn change<T>(
        &self,
        action: impl FnOnce(&mut Session, &mut Environment) -> Result<(T, SessionChange), SyncError>,
    ) -> Result<(T, SessionChange), CommandError> {
        let mut connected_session = self.connected_session();
        let mut random_source = fill_random_bytes;
        let mut environment = Environment {
            now: now_seconds(),
            fill_random_bytes: &mut random_source,
        };
        let (answer, change) = action(&mut connected_session.session, &mut environment)?;
        if let Err(error) = self.storage.apply_change(&change) {
            self.reload_session(&mut connected_session);
            return Err(error.into());
        }
        connected_session.session.confirm_storage(&change);
        connected_session.send_messages();
        connected_session.send_status(!change.is_empty());
        self.needs_relays
            .send_replace(connected_session.session.needs_relays());
        Ok((answer, change))
    }

    /// Replaces the session after a failure, because it contains a change that is not saved.
    /// The relay connections close, and they connect again with the new session.
    fn reload_session(&self, connected_session: &mut ConnectedSession) {
        match restore_session(&self.storage) {
            Ok(session) => {
                connected_session.session = session;
                connected_session.relays.clear();
            }
            Err(error) => {
                tracing::error!(%error, "could not read the synchronization data");
            }
        }
    }

    /// Saves a new or changed trip.
    ///
    /// # Errors
    ///
    /// Returns an error when the user cannot edit the trip, or when saving fails.
    pub fn save_trip(&self, trip: &Trip) -> Result<(), CommandError> {
        self.save(|session, environment| session.save_trip(trip.clone(), environment))
    }

    /// Performs an action that does not change an open trip, and saves its change.
    ///
    /// # Errors
    ///
    /// Returns an error when the action or the storage fails. Nothing is saved then.
    pub fn save(
        &self,
        action: impl FnOnce(&mut Session, &mut Environment) -> Result<SessionChange, SyncError>,
    ) -> Result<(), CommandError> {
        self.change(|session, environment| Ok(((), action(session, environment)?)))
            .map(|_| ())
    }

    /// Sends all queued uploads as soon as the rate of each relay permits.
    fn flush_uploads(&self) {
        let mut connected_session = self.connected_session();
        connected_session.session.flush_uploads();
        connected_session.send_messages();
    }

    /// Sends the status to a channel now and after each change.
    fn watch(&self, watcher: Channel<SynchronizationStatus>) {
        let mut connected_session = self.connected_session();
        connected_session.watcher = Some(watcher);
        // The timer for the status must run also if no relay is reachable.
        connected_session.send_messages();
        connected_session.send_status(true);
    }

    /// Registers an open connection to a relay. Returns the queue of messages for the relay.
    fn open_relay(&self, relay: ConnectionId) -> mpsc::UnboundedReceiver<String> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut connected_session = self.connected_session();
        connected_session.relays.insert(relay, sender);
        connected_session.session.open_relay(relay);
        connected_session.send_messages();
        connected_session.send_status(false);
        receiver
    }

    /// Removes a closed connection to a relay.
    fn close_relay(&self, relay: ConnectionId) {
        let mut connected_session = self.connected_session();
        connected_session.relays.remove(&relay);
        connected_session.session.close_relay(relay);
        connected_session.send_messages();
        connected_session.send_status(false);
    }
}

impl ConnectedSession {
    /// Returns the time of the upload clock of the session.
    fn read_clock(&self) -> Duration {
        self.started_at.elapsed()
    }

    /// Puts the messages of the session in the queues of the relays, and records when the session
    /// needs the next call.
    fn send_messages(&mut self) {
        let clock = self.read_clock();
        for (relay, message) in self.session.take_messages(clock) {
            if let Some(sender) = self.relays.get(&relay) {
                // The queue is only closed when the connection ends, and the next connection sends
                // all data again.
                sender.send(message).ok();
            }
        }
        let next_timer = self.session.next_timer_time();
        self.next_timer
            .send_replace(next_timer.map(|time| self.started_at + time));
    }

    /// Sends the status to the frontend if it changed. `always` also sends an equal status, because
    /// the frontend then reads the trip list again.
    fn send_status(&mut self, always: bool) {
        let Some(watcher) = &self.watcher else {
            return;
        };
        let status = self.session.describe_status();
        if always || self.last_status.as_ref() != Some(&status) {
            // The channel only fails when the window is closed.
            watcher.send(status.clone()).ok();
            self.last_status = Some(status);
        }
    }
}

/// Starts one task for each relay, and one task for the session timer. A relay task connects
/// only while the session needs relays.
pub fn start(app: &AppHandle) {
    let urls: Vec<String> = match std::env::var(RELAY_URLS_VARIABLE) {
        Ok(urls) => urls.split(',').map(str::to_owned).collect(),
        Err(_) => RELAY_URLS.map(str::to_owned).to_vec(),
    };
    for (index, url) in (0..).zip(urls) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            keep_connected(&app, ConnectionId(index), &url).await;
        });
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move { run_session_timer(&app).await });
}

/// Sends each delayed upload at its time, and sends the status when a trip becomes overdue.
async fn run_session_timer(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut next_timer = state
        .synchronizer
        .connected_session()
        .next_timer
        .subscribe();
    loop {
        let time = *next_timer.borrow_and_update();
        let is_due = async {
            match time {
                Some(time) => tokio::time::sleep_until(time).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = is_due => {
                let mut connected_session = state.synchronizer.connected_session();
                connected_session.send_messages();
                connected_session.send_status(false);
            }
            // The sender is in `AppState`, which exists until the app ends.
            result = next_timer.changed() => if result.is_err() {
                return;
            },
        }
    }
}

/// Connects to a relay again after each failure.
async fn keep_connected(app: &AppHandle, relay: ConnectionId, url: &str) {
    let state = app.state::<AppState>();
    let mut needs_relays = state.synchronizer.needs_relays.subscribe();
    let mut delay = SHORTEST_RECONNECT_DELAY;
    loop {
        // The sender is in `AppState`, which exists until the app ends.
        if needs_relays.wait_for(|needed| *needed).await.is_err() {
            return;
        }
        match tokio_tungstenite::connect_async(url).await {
            Ok((socket, _)) => {
                tracing::info!(url, "connected to a relay");
                let outgoing = state.synchronizer.open_relay(relay);
                let result = exchange_messages(&state, relay, socket, outgoing, &mut delay).await;
                state.synchronizer.close_relay(relay);
                tracing::info!(url, ?result, "disconnected from a relay");
            }
            Err(error) => tracing::info!(url, %error, "could not connect to a relay"),
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(LONGEST_RECONNECT_DELAY);
    }
}

/// A connection to a relay.
type RelaySocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Sends and receives messages until the connection ends. Resets `delay` when the relay sends
/// something, so that a relay that only accepts connections does not get a request every second.
async fn exchange_messages(
    state: &AppState,
    relay: ConnectionId,
    mut socket: RelaySocket,
    mut outgoing: mpsc::UnboundedReceiver<String>,
    delay: &mut Duration,
) -> Result<(), tungstenite::Error> {
    let mut is_tested = false;
    loop {
        tokio::select! {
            message = outgoing.recv() => match message {
                Some(message) => socket.send(Message::text(message)).await?,
                None => return socket.close(None).await,
            },
            message = tokio::time::timeout(KEEPALIVE_INTERVAL, socket.next()) => match message {
                Ok(Some(message)) => {
                    is_tested = false;
                    *delay = SHORTEST_RECONNECT_DELAY;
                    if let Message::Text(text) = message?
                        && receive_message(state, relay, &text)
                    {
                        return Ok(());
                    }
                }
                Ok(None) => return Ok(()),
                Err(_) if is_tested => return Ok(()),
                Err(_) => {
                    is_tested = true;
                    socket.send(Message::text(KEEPALIVE_MESSAGE)).await?;
                }
            },
        }
    }
}

/// Processes a message from a relay. Returns whether the connection must close.
fn receive_message(state: &AppState, relay: ConnectionId, message: &str) -> bool {
    let clock = state.synchronizer.connected_session().read_clock();
    let result = state.change_trips(|session, environment| {
        let answer = session.receive_message(relay, message, clock, environment);
        Ok(((answer.messages, answer.is_closed), answer.change))
    });
    match result {
        Ok((messages, is_closed)) => {
            if let Some(sender) = state.synchronizer.connected_session().relays.get(&relay) {
                for message in messages {
                    sender.send(message).ok();
                }
            }
            is_closed
        }
        Err(error) => {
            tracing::error!(%error, "could not save a change from a relay");
            true
        }
    }
}

/// Sends the status of the synchronization to `events` now and after each change. The frontend
/// reads the trips and travellers again when it receives a status.
#[tauri::command]
#[specta::specta]
pub fn watch_synchronization(state: State<'_, AppState>, events: Channel<SynchronizationStatus>) {
    state.synchronizer.watch(events);
}

/// Sends all queued uploads without their delay, because the user can close the app soon.
#[tauri::command]
#[specta::specta]
pub fn flush_uploads(state: State<'_, AppState>) {
    state.synchronizer.flush_uploads();
}

/// Changes the name that other people see next to the trips that this user edits.
#[tauri::command]
#[specta::specta]
pub fn set_editor_name(state: State<'_, AppState>, name: String) -> Result<(), CommandError> {
    state
        .synchronizer
        .save(|session, environment| session.set_editor_name(name, environment))
}

/// Unpairs another device of the user. The device keeps a copy of its trips, and it receives no
/// later changes from the other devices.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn unpair_device(
    state: State<'_, AppState>,
    device_id: Uuid,
) -> Result<(), CommandError> {
    state.change_trips(|session, environment| {
        Ok(((), session.unpair_device(DeviceId(device_id), environment)?))
    })
}

/// Starts the synchronization of all trips and travellers, and returns the link that pairs another
/// device. The other devices of the user show `device_name` for this device. A later call changes
/// the name and returns the same link.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn create_pairing_link(
    state: State<'_, AppState>,
    device_name: String,
) -> Result<String, CommandError> {
    let trips = state.storage.list_saved_trips()?;
    let travellers = state.storage.list_travellers()?;
    let content = DeviceContent {
        name: &device_name,
        trips: &trips,
        travellers: &travellers,
    };
    state.change_trips(|session, environment| {
        let change = session.synchronize_everything(&content, environment)?;
        let link = session
            .find_pairing_invitation()
            .map(|invitation| invitation.to_link());
        Ok((link.unwrap_or_default(), change))
    })
}

/// Shares a trip and returns the link for the receiver.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn create_trip_link(
    state: State<'_, AppState>,
    trip_id: TripId,
    right: ShareRight,
) -> Result<String, CommandError> {
    let saved = find_saved_trip(&state, trip_id)?;
    state.change_trips(|session, environment| {
        let (invitation, change) = session.share_trip(&saved, right, environment)?;
        Ok((invitation.to_link(), change))
    })
}

/// Returns a stored trip with the time of its last change.
fn find_saved_trip(state: &AppState, trip_id: TripId) -> Result<SavedTrip, CommandError> {
    state
        .storage
        .list_saved_trips()?
        .into_iter()
        .find(|saved| saved.trip.id == trip_id)
        .ok_or(CommandError::TripNotFound(trip_id))
}

/// Returns what a link gives access to, so that the user can confirm it.
#[tauri::command]
#[specta::specta]
pub fn read_invitation(link: String) -> Result<InvitationKind, CommandError> {
    Ok(parse_invitation(&link)?.kind())
}

/// Reads a link that another device or person created.
fn parse_invitation(link: &str) -> Result<Invitation, CommandError> {
    Invitation::from_text(link).map_err(|_| CommandError::InvalidInvitation)
}

/// Pairs the device or opens a shared trip. The trips arrive later. `device_name` has no effect for
/// a shared trip.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn accept_invitation(
    state: State<'_, AppState>,
    link: String,
    device_name: String,
) -> Result<(), CommandError> {
    let invitation = parse_invitation(&link)?;
    let trips = state.storage.list_saved_trips()?;
    let travellers = state.storage.list_travellers()?;
    let content = DeviceContent {
        name: &device_name,
        trips: &trips,
        travellers: &travellers,
    };
    state.change_trips(|session, environment| {
        let change = session.accept_invitation(invitation, &content, environment)?;
        Ok(((), change))
    })
}

/// Deletes a shared trip for all people.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn delete_trip_for_everyone(
    state: State<'_, AppState>,
    trip_id: TripId,
) -> Result<(), CommandError> {
    state.change_trips(|session, environment| {
        Ok(((), session.delete_trip_for_everyone(trip_id, environment)?))
    })
}

/// Deletes a shared trip for all other people.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn stop_sharing_trip(
    state: State<'_, AppState>,
    trip_id: TripId,
) -> Result<(), CommandError> {
    state.change_trips(|session, environment| {
        Ok(((), session.stop_sharing_trip(trip_id, environment)?))
    })
}

/// Saves a private copy of a trip and returns it.
#[tauri::command]
#[specta::specta]
pub fn copy_trip(state: State<'_, AppState>, trip_id: TripId) -> Result<Trip, CommandError> {
    let mut trip = find_saved_trip(&state, trip_id)?.trip;
    trip.id = TripId::new_v7();
    state.synchronizer.save_trip(&trip)?;
    Ok(trip)
}
