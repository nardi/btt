//! The trips and travellers of one device, connected to the relays.
//!
//! Contains [`Session`]. Each method that changes something returns a [`SessionChange`]. The
//! application performs these steps for each change:
//!
//! 1. It saves the change in one transaction.
//! 2. It calls [`Session::confirm_storage`].
//! 3. It sends the messages from [`Session::take_messages`], and sets a timer for
//!    [`Session::next_timer_time`].

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use btt_model::{CommandError, Traveller, TravellerId, Trip, TripId};
use otw::{
    Blob, ClientError, ConnectionId, Content, CopyId, Environment, ObjectId, SealError, SlotId,
    SpaceAccess, SpaceId, SpaceSecret, StorageChange, StoredHead, TransportCommand, TransportEvent,
};
use otw_devices::{DeviceGroup, DeviceId, GroupChange, GroupError, KeyUpdate, MembershipUpdate};
use otw_nostr::{RelayPool, UploadPriority};
use serde::{Deserialize, Serialize};
use specta::Type;
use uuid::Uuid;

use crate::{
    identity::UserId,
    invitation::{Invitation, InvitationError},
    record::{PersonalRecord, TripRecord, TripRelation},
};

mod devices;
mod settings;
mod spaces;

pub use settings::{SynchronizationScope, SynchronizationSettings};
use spaces::{TravellerCopy, TripCopy};

/// The relays that all installations use. A [`ConnectionId`] is an index in this list.
///
/// The links do not contain relay addresses, so a relay in this list can be replaced later. At
/// least one relay must stay in the list until all users have the new version.
pub const RELAY_URLS: [&str; 3] = [
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://relay.primal.net",
];

/// The time that a trip can wait for a relay before it is [`TripDelivery::Overdue`]. It is longer
/// than the longest delay of an upload.
pub const CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(30);

/// A head that the application saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHead {
    /// The space that contains the object.
    pub space: SpaceId,
    /// The slot of the head. The space and the slot identify the head.
    pub slot: SlotId,
    /// The copy that the head belongs to.
    pub copy: CopyId,
    /// The encrypted version.
    pub blob: Blob,
}

/// A trip for the trip table of the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedTrip {
    /// The trip.
    pub trip: Trip,
    /// The time of the last edit, in seconds since the Unix epoch.
    pub edited_at: u64,
}

/// The name of a device and everything that the application saved on it.
#[derive(Clone, Copy, Debug)]
pub struct DeviceContent<'a> {
    /// The name that the user gave to the device.
    pub name: &'a str,
    /// All trips.
    pub trips: &'a [SavedTrip],
    /// All travellers.
    pub travellers: &'a [Traveller],
}

/// The data that the application must save in one transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use = "The session does not publish a change that is not saved."]
pub struct SessionChange {
    /// The new settings, if they changed.
    pub settings: Option<SynchronizationSettings>,
    /// The changed heads, in this order.
    pub heads: Vec<StorageChange>,
    /// The spaces whose heads must be deleted.
    pub closed_spaces: Vec<SpaceId>,
    /// The new and changed trips.
    pub saved_trips: Vec<SavedTrip>,
    /// The trips that must be deleted.
    pub removed_trips: Vec<TripId>,
    /// The new and changed travellers.
    pub saved_travellers: Vec<Traveller>,
    /// The travellers that must be deleted.
    pub removed_travellers: Vec<TravellerId>,
}

impl SessionChange {
    /// Reports whether there is nothing to save.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn save_trip(&mut self, trip: Trip, edited_at: u64) {
        self.removed_trips.retain(|removed| *removed != trip.id);
        self.saved_trips.retain(|saved| saved.trip.id != trip.id);
        self.saved_trips.push(SavedTrip { trip, edited_at });
    }

    fn remove_trip(&mut self, trip_id: TripId) {
        self.removed_trips.retain(|removed| *removed != trip_id);
        self.saved_trips.retain(|saved| saved.trip.id != trip_id);
        self.removed_trips.push(trip_id);
    }

    fn save_traveller(&mut self, traveller: Traveller) {
        self.remove_traveller(traveller.id);
        self.removed_travellers.pop();
        self.saved_travellers.push(traveller);
    }

    fn remove_traveller(&mut self, id: TravellerId) {
        self.removed_travellers.retain(|removed| *removed != id);
        self.saved_travellers.retain(|saved| saved.id != id);
        self.removed_travellers.push(id);
    }
}

/// What the receiver of a trip link can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ShareRight {
    /// The receiver can edit and delete the trip.
    Edit,
    /// The receiver can see the trip and its later changes.
    View,
}

/// Whether the user can edit a trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
pub enum TripEditability {
    /// The user can edit the trip.
    Editable,
    /// The user has a link that only shows the trip.
    ViewOnly,
    /// A newer app saved the trip, so an edit in this app can delete data.
    NeedsNewerApp,
}

/// Whether a relay confirmed a trip in time, for the user interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
pub enum TripDelivery {
    /// A relay has the latest version of the trip, or the trip waits for less than
    /// [`CONFIRMATION_TIMEOUT`].
    OnTime,
    /// No relay confirmed the trip for [`CONFIRMATION_TIMEOUT`], so other devices can have a
    /// different version.
    Overdue,
}

/// The connection of a trip to other devices, for the user interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct TripSynchronization {
    /// The trip on this device.
    pub trip_id: TripId,
    /// Whether the user can edit the trip.
    pub editability: TripEditability,
    /// How the user is connected to the trip.
    pub sharing: TripSharing,
    /// Who added the trip.
    pub creator: TripAuthor,
    /// Who saved the last version.
    pub last_editor: TripAuthor,
    /// The time of the last version, in seconds since the Unix epoch.
    pub edited_at: u32,
    /// Whether simultaneous edits made more than one copy of the trip.
    pub has_other_copies: bool,
    /// Whether a relay confirmed the trip in time.
    pub delivery: TripDelivery,
}

/// Who saved a version of a trip, for the user interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub enum TripAuthor {
    /// The user, on this device.
    ThisDevice,
    /// The user, on a paired device.
    PairedDevice {
        /// The name of the device, or an empty text if the name has not arrived.
        name: String,
    },
    /// Another person.
    OtherPerson {
        /// The name that the person chose, or an empty text. If the creator and the last editor of
        /// a trip have the same name, a short code from the user ID follows the name.
        name: String,
    },
}

/// A device that is paired with this one, for the user interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct PairedDevice {
    /// The device, or `None` if its ID and name have not arrived.
    #[specta(type = Option<Uuid>)]
    pub device_id: Option<DeviceId>,
    /// The name of the device, or an empty text if the name has not arrived.
    pub name: String,
}

/// How the user is connected to a trip, for the user interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
pub enum TripSharing {
    /// Only the devices of the user have the trip.
    Private,
    /// The user shared the trip.
    SharedByUser,
    /// The user opened the link of another person.
    ReceivedByLink,
}

impl From<TripRelation> for TripSharing {
    fn from(relation: TripRelation) -> Self {
        match relation {
            TripRelation::Private => Self::Private,
            TripRelation::ReceivedByLink => Self::ReceivedByLink,
            TripRelation::SharedByUser => Self::SharedByUser,
        }
    }
}

/// The state of the synchronization, for the user interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct SynchronizationStatus {
    /// Whether the device sends all trips to the relays.
    pub synchronizes_everything: bool,
    /// The name of this device, or an empty text if the user has not named it.
    pub device_name: String,
    /// The other devices of the user.
    pub paired_devices: Vec<PairedDevice>,
    /// The name that other people see.
    pub editor_name: String,
    /// The number of relays that are connected.
    pub connected_relay_count: u32,
    /// Whether at least one relay has all data of this device.
    pub is_uploaded: bool,
    /// Whether a relay refused data because the clock of this device is wrong.
    pub is_clock_wrong: bool,
    /// The number of trips that only a newer app can show.
    pub trips_that_need_newer_app: u32,
    /// The connected trips.
    pub trips: Vec<TripSynchronization>,
}

/// The reason why the session cannot perform an action.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    /// The device has no such trip.
    #[error("The trip does not exist.")]
    TripNotFound(TripId),
    /// The user cannot edit the trip.
    #[error("The trip can only be viewed.")]
    ReadOnlyTrip,
    /// The text is not a complete link.
    #[error(transparent)]
    Invitation(#[from] InvitationError),
    /// The user entered the pairing code on the device that created it.
    #[error("This is the pairing code of this device. Enter it on the other device.")]
    OwnPairingCode,
    /// The user unpaired the device that created the pairing code.
    #[error("The other device was unpaired. Connect it to the internet and create a new code.")]
    UnpairedDevice,
    /// The object cannot be saved.
    #[error(transparent)]
    Client(ClientError),
    /// The data contains a value that the saved format does not support.
    #[error("The data cannot be saved.")]
    UnsupportedRecord,
}

impl From<ClientError> for SyncError {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::ReadOnly => Self::ReadOnlyTrip,
            other => Self::Client(other),
        }
    }
}

impl From<GroupError> for SyncError {
    fn from(error: GroupError) -> Self {
        match error {
            GroupError::OwnPairingCode => Self::OwnPairingCode,
            GroupError::UnpairedDevice => Self::UnpairedDevice,
            GroupError::UnsupportedRecord => Self::UnsupportedRecord,
            GroupError::Client(error) => error.into(),
        }
    }
}

impl From<SyncError> for CommandError {
    fn from(error: SyncError) -> Self {
        match error {
            SyncError::TripNotFound(trip_id) => Self::TripNotFound(trip_id),
            SyncError::ReadOnlyTrip => Self::ReadOnlyTrip,
            SyncError::Invitation(_) => Self::InvalidInvitation,
            SyncError::OwnPairingCode => Self::OwnPairingCode,
            SyncError::UnpairedDevice => Self::UnpairedDevice,
            SyncError::Client(_) | SyncError::UnsupportedRecord => Self::Synchronization {
                message: error.to_string(),
            },
        }
    }
}

/// The open spaces of a device and its relay connections.
#[derive(Default)]
pub struct Session {
    settings: SynchronizationSettings,
    /// The paired devices and all open spaces.
    group: DeviceGroup<PersonalRecord>,
    /// The trips in the open spaces, as the application knows them.
    trips: BTreeMap<TripId, TripCopy>,
    /// The travellers in the open spaces, as the application knows them.
    travellers: BTreeMap<TravellerId, TravellerCopy>,
    /// The connections to the relays, with their upload queues.
    relays: RelayPool,
    /// Whether the next call of [`Session::take_messages`] ends the wait of the queued uploads.
    is_flush_due: bool,
    is_clock_wrong: bool,
    /// The trips that no relay confirmed, each with the time since which it waits.
    waiting_since: BTreeMap<TripId, Duration>,
    /// The time of the last call of [`Session::take_messages`].
    latest_clock: Duration,
}

impl Session {
    /// Opens the spaces that the device saved.
    ///
    /// Heads that this device cannot decrypt are ignored.
    pub fn restore(settings: SynchronizationSettings, heads: Vec<SavedHead>) -> Self {
        let mut saved_heads: BTreeMap<SpaceId, Vec<SavedHead>> = BTreeMap::new();
        for head in heads {
            saved_heads.entry(head.space).or_default().push(head);
        }
        let keys = settings.scope.find_device_keys().cloned();
        let group = DeviceGroup::restore(keys, |access| {
            saved_heads
                .remove(&access.derive_space_id())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|head| {
                    Some(StoredHead {
                        copy: head.copy,
                        version: otw::space::open_blob(access, &head.blob).ok()?,
                        blob: head.blob,
                    })
                })
                .collect()
        });
        let mut session = Self {
            settings,
            group,
            ..Self::default()
        };
        // The saved heads are complete, so the session has nothing to change.
        session.record_content_changes(&mut SessionChange::default());
        session
    }

    /// Lists all trips and travellers in the open spaces as a change.
    ///
    /// The application applies it after [`Session::restore`]. After an update of the app, a trip
    /// can contain fields that the old version did not read.
    pub fn list_restored_objects(&self) -> SessionChange {
        let mut change = SessionChange::default();
        for decoded in self.trips.values().filter_map(|trip| trip.decoded.as_ref()) {
            let record = &decoded.record;
            change.save_trip(record.trip.clone(), record.edited_at);
        }
        change.saved_travellers = self
            .travellers
            .values()
            .map(|copy| copy.traveller.clone())
            .collect();
        change
    }

    fn synchronizes_everything(&self) -> bool {
        matches!(self.settings.scope, SynchronizationScope::Everything(_))
    }

    /// Adds a change of the group to a change of the session.
    fn record_group_change(
        &mut self,
        group_change: GroupChange<PersonalRecord>,
        change: &mut SessionChange,
    ) {
        change.heads.extend(group_change.heads);
        change.closed_spaces.extend(group_change.closed_spaces);
        let settings_before = self.settings.clone();
        // A device that leaves its group disconnects from all other devices and people. The
        // application keeps the trips and travellers, so the change does not list them as removed.
        if let MembershipUpdate::Left { devices, .. } = group_change.membership {
            self.settings.user_name = devices
                .into_values()
                .map(|device| device.profile.user_name)
                .chain([self.settings.user_name.clone()])
                .max()
                .unwrap_or_default();
            self.settings.scope = SynchronizationScope::Off;
            self.settings.user = None;
            self.trips.clear();
            self.travellers.clear();
        }
        match group_change.keys {
            KeyUpdate::Unchanged => {}
            KeyUpdate::Replaced(keys) => {
                self.settings.scope = if self.synchronizes_everything() {
                    SynchronizationScope::Everything(keys)
                } else {
                    SynchronizationScope::SharedTrips(keys)
                };
            }
            KeyUpdate::Deleted => self.settings.scope = SynchronizationScope::Off,
        }
        if self.settings != settings_before {
            change.settings = Some(self.settings.clone());
        }
    }

    /// Adds records to the personal space of this device.
    fn write_records(
        &mut self,
        records: Vec<(ObjectId, PersonalRecord)>,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), SyncError> {
        let group_change = self.group.create_records(records, environment)?;
        self.record_group_change(group_change, change);
        Ok(())
    }

    /// Saves a new or changed trip.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the user cannot edit the trip, or if a connected trip becomes too
    /// large for a relay. The trip on the device must then keep its earlier state.
    pub fn save_trip(
        &mut self,
        trip: Trip,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        let edited_at = environment.now;
        let trip_id = trip.id;
        if let Some(saved) = self.trips.get(&trip_id) {
            if self.find_editability(saved) != TripEditability::Editable {
                return Err(SyncError::ReadOnlyTrip);
            }
            let creator = saved
                .decoded
                .as_ref()
                .map(|decoded| decoded.record.creator.clone())
                .unwrap_or_default();
            let value = TripRecord {
                trip: trip.clone(),
                creator,
                editor: self.describe_author(),
                edited_at,
            }
            .encode();
            change.heads.push(self.group.client_mut().edit_copy(
                saved.space,
                saved.copy,
                Content::Value(value),
                environment,
            )?);
            self.update_content(environment, &mut change)?;
        } else if self.synchronizes_everything() {
            let record = self.create_trip_record(&trip, edited_at);
            if let Some(access) =
                self.create_private_trip_space(&record, environment, &mut change)?
            {
                self.write_records(vec![access], environment, &mut change)?;
            }
            self.update_content(environment, &mut change)?;
        }
        change.save_trip(trip, edited_at);
        Ok(change)
    }

    /// Creates the record of a trip that is not connected yet.
    fn create_trip_record(&self, trip: &Trip, edited_at: u64) -> TripRecord {
        TripRecord {
            trip: trip.clone(),
            creator: self.describe_author(),
            editor: self.describe_author(),
            edited_at,
        }
    }

    /// Creates a space for a trip that only the devices of the user open. It returns `None` for a
    /// trip that is too large for a relay, which stays on this device only.
    ///
    /// The space closes at the next change of the group, unless the returned record is in the
    /// personal space then.
    fn create_private_trip_space(
        &mut self,
        record: &TripRecord,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<Option<(ObjectId, PersonalRecord)>, SyncError> {
        match self.create_trip_space(record, TripRelation::Private, environment, change) {
            Ok((_, access)) => Ok(Some(access)),
            Err(SyncError::Client(ClientError::Seal(SealError::TooLarge))) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Creates a space that contains a trip. It returns the space and the record that gives access
    /// to it, which the caller adds to the personal space.
    fn create_trip_space(
        &mut self,
        trip_record: &TripRecord,
        relation: TripRelation,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(SpaceId, (ObjectId, PersonalRecord)), SyncError> {
        let base = SpaceSecret::from_bytes(environment.create_random_bytes());
        let recorded_access = SpaceAccess::Editor(base);
        let access = self
            .group
            .derive_linked_access(&relation.link_space(&recorded_access));
        let space = access.derive_space_id();
        let client = self.group.client_mut();
        client.add_space(access, Vec::new());
        let object = ObjectId(environment.create_random_bytes());
        let created = client.create_object(
            space,
            object,
            CopyId(trip_record.trip.id.0.into_bytes()),
            trip_record.encode(),
            environment,
        );
        match created {
            Ok(head) => change.heads.push(head),
            Err(error) => {
                client.remove_space(space);
                return Err(error.into());
            }
        }
        let record = PersonalRecord::TripAccess {
            access: recorded_access,
            relation,
        };
        let object = ObjectId(environment.create_random_bytes());
        Ok((space, (object, record)))
    }

    /// Removes a trip from all devices of the user.
    ///
    /// Other people keep a shared trip. If simultaneous edits made several copies, only this copy
    /// is deleted, and it is deleted for all people. A person who can only view the trip removes
    /// all copies together.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the change cannot be encrypted.
    pub fn remove_trip(
        &mut self,
        trip_id: TripId,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        let Some(TripCopy { space, copy, .. }) = self.trips.get(&trip_id) else {
            change.remove_trip(trip_id);
            return Ok(change);
        };
        let (space, copy) = (*space, *copy);
        let has_other_copies = self.group.client().list_copies(space).count() > 1;
        if has_other_copies && self.can_write(space) {
            let head =
                self.group
                    .client_mut()
                    .edit_copy(space, copy, Content::Deletion, environment)?;
            change.heads.push(head);
        } else {
            for record in self.list_trip_access_records(space) {
                let group_change =
                    self.group
                        .remove_record(record.space, record.copy, environment)?;
                self.record_group_change(group_change, &mut change);
            }
        }
        self.update_content(environment, &mut change)?;
        Ok(change)
    }

    fn find_trip_space(&self, trip_id: TripId) -> Result<SpaceId, SyncError> {
        self.trips
            .get(&trip_id)
            .map(|trip| trip.space)
            .ok_or(SyncError::TripNotFound(trip_id))
    }

    /// Deletes all copies of a trip for all people.
    ///
    /// The space stays open. If another person edited the trip before the deletion arrived, the
    /// edited trip therefore appears again and is not lost.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the trip is not connected or the user cannot edit it.
    pub fn delete_trip_for_everyone(
        &mut self,
        trip_id: TripId,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        let space = self.find_trip_space(trip_id)?;
        let client = self.group.client_mut();
        let copies: Vec<CopyId> = client.list_copies(space).map(|(copy, _)| copy).collect();
        for copy in copies {
            change
                .heads
                .push(client.edit_copy(space, copy, Content::Deletion, environment)?);
        }
        self.update_content(environment, &mut change)?;
        Ok(change)
    }

    /// Deletes a trip for all other people. The devices of the user keep a private trip.
    ///
    /// Another person can still have the last version that they received.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the trip is not connected or the user cannot edit it.
    pub fn stop_sharing_trip(
        &mut self,
        trip_id: TripId,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let space = self.find_trip_space(trip_id)?;
        let records: Vec<TripRecord> = self
            .trips
            .values()
            .filter(|trip| trip.space == space)
            .filter_map(|trip| Some(trip.decoded.as_ref()?.record.clone()))
            .collect();
        let mut change = self.delete_trip_for_everyone(trip_id, environment)?;
        if self.synchronizes_everything() {
            let mut access_records = Vec::new();
            for record in &records {
                access_records.extend(self.create_private_trip_space(
                    record,
                    environment,
                    &mut change,
                )?);
            }
            self.write_records(access_records, environment, &mut change)?;
            self.update_content(environment, &mut change)?;
        }
        for record in records {
            change.save_trip(record.trip, record.edited_at);
        }
        Ok(change)
    }

    /// Saves a new or changed traveller.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the traveller cannot be encrypted.
    pub fn save_traveller(
        &mut self,
        traveller: Traveller,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        if self.synchronizes_everything() {
            if let Some(existing) = self.travellers.get(&traveller.id) {
                let record = PersonalRecord::Traveller(traveller.clone());
                let group_change =
                    self.group
                        .edit_record(existing.space, existing.copy, record, environment)?;
                self.record_group_change(group_change, &mut change);
            } else {
                let record = create_traveller_record(&traveller);
                self.write_records(vec![record], environment, &mut change)?;
            }
            self.update_content(environment, &mut change)?;
        }
        change.save_traveller(traveller);
        Ok(change)
    }

    /// Deletes a traveller on all devices of the user.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the change cannot be encrypted.
    pub fn remove_traveller(
        &mut self,
        traveller_id: TravellerId,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        if let Some(existing) = self.travellers.get(&traveller_id) {
            let group_change =
                self.group
                    .remove_record(existing.space, existing.copy, environment)?;
            self.record_group_change(group_change, &mut change);
            // The ID of another copy can change after the deletion.
            self.update_content(environment, &mut change)?;
        } else {
            change.remove_traveller(traveller_id);
        }
        Ok(change)
    }

    /// Creates the keys and the user ID if the device has none.
    fn start_synchronization(
        &mut self,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), SyncError> {
        if self.settings.scope == SynchronizationScope::Off {
            let group_change = self.group.create_keys(environment)?;
            self.record_group_change(group_change, change);
            self.save_user(create_user_id(environment), change);
        }
        Ok(())
    }

    fn save_user(&mut self, user: UserId, change: &mut SessionChange) {
        if self.settings.user != Some(user) {
            self.settings.user = Some(user);
            change.settings = Some(self.settings.clone());
        }
    }

    /// Discards the keys of the group, together with all spaces.
    fn discard_group(&mut self) {
        self.group = DeviceGroup::default();
        for relay in self.relays.list_relays() {
            self.group.client_mut().add_connection(relay);
        }
    }

    /// Names the device and connects all its trips and travellers. A later call only changes the
    /// name.
    ///
    /// A trip that is too large for a relay stays on this device only.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if an object cannot be encrypted.
    pub fn synchronize_everything(
        &mut self,
        content: &DeviceContent,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        self.connect_everything(content, environment, &mut change)?;
        Ok(change)
    }

    fn connect_everything(
        &mut self,
        content: &DeviceContent,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), SyncError> {
        self.start_synchronization(environment, change)?;
        self.write_device_record(content.name, environment, change)?;
        self.connect_content(content, environment, change)
    }

    /// Connects all trips and travellers of a device that only synchronizes shared trips.
    fn connect_content(
        &mut self,
        content: &DeviceContent,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), SyncError> {
        if let SynchronizationScope::SharedTrips(keys) = &self.settings.scope {
            self.settings.scope = SynchronizationScope::Everything(keys.clone());
            change.settings = Some(self.settings.clone());
            let mut records = Vec::new();
            for saved in content.trips {
                if !self.trips.contains_key(&saved.trip.id) {
                    let record = self.create_trip_record(&saved.trip, saved.edited_at);
                    records.extend(self.create_private_trip_space(&record, environment, change)?);
                }
            }
            records.extend(content.travellers.iter().map(create_traveller_record));
            // One call for all records, so the group updates its spaces only one time.
            self.write_records(records, environment, change)?;
        }
        self.update_content(environment, change)?;
        Ok(())
    }

    /// Creates the invitation for a trip. The trip is connected first if it is not connected yet.
    ///
    /// If the user can only view the trip, the receiver can also only view it.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the trip is too large for a relay.
    pub fn share_trip(
        &mut self,
        saved: &SavedTrip,
        right: ShareRight,
        environment: &mut Environment,
    ) -> Result<(Invitation, SessionChange), SyncError> {
        let mut change = SessionChange::default();
        let settings_before = self.settings.clone();
        self.start_synchronization(environment, &mut change)?;
        let space = if let Ok(space) = self.find_trip_space(saved.trip.id) {
            self.mark_as_shared(space, environment, &mut change)?;
            self.update_author_names(space, environment, &mut change)?;
            space
        } else {
            let record = self.create_trip_record(&saved.trip, saved.edited_at);
            let created = self.create_trip_space(
                &record,
                TripRelation::SharedByUser,
                environment,
                &mut change,
            );
            match created {
                Ok((space, access)) => {
                    self.write_records(vec![access], environment, &mut change)?;
                    space
                }
                Err(error) => {
                    // The application does not save the new settings, so the session must not use
                    // them either.
                    if settings_before.scope == SynchronizationScope::Off {
                        self.discard_group();
                    }
                    self.settings = settings_before;
                    return Err(error);
                }
            }
        };
        self.update_content(environment, &mut change)?;
        let access = self
            .group
            .client()
            .find_access(space)
            .ok_or(ClientError::SpaceNotOpen)?;
        let access = match right {
            ShareRight::Edit => access.clone(),
            ShareRight::View => access.to_viewer(),
        };
        Ok((Invitation::Trip(access), change))
    }

    /// Changes the relation of a private trip to [`TripRelation::SharedByUser`].
    fn mark_as_shared(
        &mut self,
        space: SpaceId,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), SyncError> {
        let access = self
            .group
            .client()
            .find_access(space)
            .ok_or(ClientError::SpaceNotOpen)?;
        // Other people do not know the key changes, so the record of a shared trip contains the
        // current secret.
        let shared_record = PersonalRecord::TripAccess {
            access: access.clone(),
            relation: TripRelation::SharedByUser,
        };
        for record in self.list_trip_access_records(space) {
            if let PersonalRecord::TripAccess {
                relation: TripRelation::Private,
                ..
            } = record.record
            {
                let group_change = self.group.edit_record(
                    record.space,
                    record.copy,
                    shared_record.clone(),
                    environment,
                )?;
                self.record_group_change(group_change, change);
            }
        }
        Ok(())
    }

    /// Writes the current name of the user in the trips of a space that the devices of the user
    /// created or edited. The user can choose the name after the last edit.
    fn update_author_names(
        &mut self,
        space: SpaceId,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), ClientError> {
        let directory = self.create_author_directory();
        let user = self.describe_author();
        let mut updated_trips = Vec::new();
        for trip in self.trips.values().filter(|trip| trip.space == space) {
            let Some(decoded) = &trip.decoded else {
                continue;
            };
            if self.find_editability(trip) != TripEditability::Editable {
                continue;
            }
            let mut updated = decoded.record.clone();
            for author in [&mut updated.creator, &mut updated.editor] {
                if directory.is_user(author) {
                    author.name.clone_from(&user.name);
                    author.user = user.user;
                }
            }
            if updated != decoded.record {
                updated_trips.push((trip.copy, updated));
            }
        }
        for (copy, record) in updated_trips {
            change.heads.push(self.group.client_mut().edit_copy(
                space,
                copy,
                Content::Value(record.encode()),
                environment,
            )?);
        }
        Ok(())
    }

    /// Opens a trip that another person shared. The trip arrives later from a relay.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the keys cannot be encrypted.
    pub fn open_shared_trip(
        &mut self,
        access: SpaceAccess,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        self.start_synchronization(environment, &mut change)?;
        let is_new = match self.group.client().find_access(access.derive_space_id()) {
            None => true,
            Some(SpaceAccess::Viewer { .. }) => matches!(access, SpaceAccess::Editor(_)),
            Some(SpaceAccess::Editor(_)) => false,
        };
        if is_new {
            let record = PersonalRecord::TripAccess {
                access,
                relation: TripRelation::ReceivedByLink,
            };
            let object = ObjectId(environment.create_random_bytes());
            self.write_records(vec![(object, record)], environment, &mut change)?;
            self.update_content(environment, &mut change)?;
        }
        Ok(change)
    }

    /// Pairs the device or opens the shared trip, as the invitation says.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Session::pair_device`] and [`Session::open_shared_trip`].
    pub fn accept_invitation(
        &mut self,
        invitation: Invitation,
        content: &DeviceContent,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        match invitation {
            Invitation::Pairing(code) => self.pair_device(&code, content, environment),
            Invitation::Trip(access) => self.open_shared_trip(access, environment),
        }
    }

    /// Reports whether the user can edit a trip. A trip that is not connected can be edited.
    pub fn find_trip_editability(&self, trip_id: TripId) -> TripEditability {
        self.trips
            .get(&trip_id)
            .map_or(TripEditability::Editable, |trip| {
                self.find_editability(trip)
            })
    }

    /// Returns the state of the synchronization.
    pub fn describe_status(&self) -> SynchronizationStatus {
        let own_device = self.group.find_own_device_id();
        let directory = self.create_author_directory();
        let trip_spaces = self.list_trip_spaces();
        let mut devices = self.group.list_devices();
        let mut trips = Vec::new();
        let mut trips_that_need_newer_app = 0;
        for (trip_id, trip) in &self.trips {
            let Some(decoded) = &trip.decoded else {
                trips_that_need_newer_app += 1;
                continue;
            };
            let record = &decoded.record;
            let (creator, last_editor) = directory.describe_authors(record);
            trips.push(TripSynchronization {
                trip_id: *trip_id,
                editability: self.find_editability(trip),
                sharing: trip_spaces
                    .get(&trip.space)
                    .map_or(TripSharing::Private, |relation| (*relation).into()),
                creator,
                last_editor,
                edited_at: u32::try_from(record.edited_at).unwrap_or(u32::MAX),
                has_other_copies: self.group.client().list_copies(trip.space).count() > 1,
                delivery: self.find_delivery(*trip_id),
            });
        }
        let unnamed_devices = std::iter::repeat_n(
            PairedDevice {
                device_id: None,
                name: String::new(),
            },
            self.group.count_unnamed_devices(),
        );
        let device_name = own_device
            .and_then(|device| devices.remove(&device))
            .map(|device| device.name)
            .unwrap_or_default();
        SynchronizationStatus {
            synchronizes_everything: self.synchronizes_everything(),
            device_name,
            paired_devices: devices
                .into_iter()
                .filter(|(id, _)| !self.group.is_unpaired(*id))
                .map(|(id, device)| PairedDevice {
                    device_id: Some(id),
                    name: device.name,
                })
                .chain(unnamed_devices)
                .collect(),
            editor_name: self.find_user_name().text,
            connected_relay_count: u32::try_from(self.relays.list_relays().count())
                .unwrap_or(u32::MAX),
            is_uploaded: self.group.client().is_uploaded(),
            is_clock_wrong: self.is_clock_wrong,
            trips_that_need_newer_app,
            trips,
        }
    }

    fn find_delivery(&self, trip_id: TripId) -> TripDelivery {
        let is_overdue = self
            .waiting_since
            .get(&trip_id)
            .is_some_and(|since| self.latest_clock.saturating_sub(*since) >= CONFIRMATION_TIMEOUT);
        if is_overdue {
            TripDelivery::Overdue
        } else {
            TripDelivery::OnTime
        }
    }

    /// Records since when each trip waits for a relay. A trip waits while no relay has its latest
    /// version. On a device that synchronizes everything, the record that gives the other devices
    /// access to the trip must be on a relay too.
    fn record_waiting_trips(&mut self, clock: Duration) {
        let client = self.group.client();
        let pending: BTreeMap<SpaceId, BTreeSet<CopyId>> = client
            .list_spaces()
            .map(|space| (space, client.list_pending_copies(space)))
            .collect();
        let is_pending = |space: SpaceId, copy: CopyId| {
            pending
                .get(&space)
                .is_some_and(|copies| copies.contains(&copy))
        };
        let spaces_with_pending_access: BTreeSet<SpaceId> = self
            .group
            .list_records()
            .filter(|record| {
                self.synchronizes_everything() && is_pending(record.space, record.copy)
            })
            .filter_map(|record| self.group.find_linked_space(record.copy))
            .collect();
        let waiting: BTreeMap<TripId, Duration> = self
            .trips
            .iter()
            .filter(|(_, trip)| {
                is_pending(trip.space, trip.copy)
                    || spaces_with_pending_access.contains(&trip.space)
            })
            .map(|(trip_id, _)| {
                let since = self.waiting_since.get(trip_id).copied();
                (*trip_id, since.unwrap_or(clock))
            })
            .collect();
        self.waiting_since = waiting;
        self.latest_clock = clock;
    }

    /// Reports whether the application must connect to the relays.
    pub fn needs_relays(&self) -> bool {
        self.synchronizes_everything() || !self.list_trip_spaces().is_empty()
    }

    /// Permits the session to publish the heads in a change. Call this only after the change is
    /// saved.
    pub fn confirm_storage(&mut self, change: &SessionChange) {
        for head in &change.heads {
            self.group.client_mut().confirm_storage(head);
            // Another device waits for this record, so the other uploads do not wait either.
            if self
                .group
                .is_group_record(head.space, head.head.version.slot)
            {
                self.is_flush_due = true;
            }
        }
    }

    /// Adds an open connection to a relay.
    pub fn open_relay(&mut self, relay: ConnectionId) {
        self.relays.open_relay(relay);
        self.group.client_mut().add_connection(relay);
        self.is_clock_wrong = false;
    }

    /// Removes a closed connection to a relay.
    pub fn close_relay(&mut self, relay: ConnectionId) {
        self.relays.close_relay(relay);
        let mut fill_random_bytes = |_: &mut [u8]| {};
        let mut environment = Environment {
            now: 0,
            fill_random_bytes: &mut fill_random_bytes,
        };
        self.group
            .client_mut()
            .receive_event(relay, &TransportEvent::Disconnected, &mut environment)
            .ok();
    }

    /// Processes a message from a relay.
    ///
    /// Returns the change and the messages that the application sends to the same relay. The
    /// application can send these messages before it saves the change.
    ///
    /// `clock` is the time for the upload delays, as for [`Session::take_messages`].
    pub fn receive_message(
        &mut self,
        relay: ConnectionId,
        message: &str,
        clock: Duration,
        environment: &mut Environment,
    ) -> RelayAnswer {
        let mut answer = RelayAnswer::default();
        let output = self.relays.receive_message(relay, message, clock);
        answer.messages = output.messages;
        for event in output.events {
            self.receive_event(relay, &event, environment, &mut answer);
        }
        answer
    }

    fn receive_event(
        &mut self,
        relay: ConnectionId,
        event: &TransportEvent,
        environment: &mut Environment,
        answer: &mut RelayAnswer,
    ) {
        match event {
            TransportEvent::Disconnected => {
                self.close_relay(relay);
                answer.is_closed = true;
                return;
            }
            // A stored upload is progress, so the wait of the trip starts again. A user who edits
            // without a pause therefore does not get a warning.
            TransportEvent::Stored { space, .. } => {
                let trips = &self.trips;
                self.waiting_since.retain(|trip_id, _| {
                    trips.get(trip_id).is_none_or(|trip| trip.space != *space)
                });
            }
            // The Nostr specification does not define this text, so each relay has its own.
            TransportEvent::Rejected { reason, .. }
                if reason.contains("future") || reason.contains("created_at") =>
            {
                self.is_clock_wrong = true;
            }
            _ => {}
        }
        let Some(group_change) = self.group.receive_event(relay, event, environment) else {
            return;
        };
        self.record_group_change(group_change, &mut answer.change);
        // An update writes only small deletions in spaces that the user can edit, so it cannot
        // fail.
        self.update_content(environment, &mut answer.change).ok();
    }

    /// Returns the messages that the application must send now, with the relay for each message. A
    /// message is returned only once for each connection.
    ///
    /// An upload of a trip or a traveller waits until it did not change for a short time, and the
    /// uploads to each relay have a highest rate. Records for pairing have no such wait. `clock` is
    /// the time since a point that the application selects, and it must not decrease.
    ///
    /// Call this after [`Session::open_relay`], [`Session::close_relay`],
    /// [`Session::confirm_storage`], [`Session::receive_message`] and [`Session::flush_uploads`],
    /// and at the time that [`Session::next_timer_time`] returns.
    pub fn take_messages(&mut self, clock: Duration) -> Vec<(ConnectionId, String)> {
        for (relay, command) in self.group.client_mut().list_commands() {
            if let TransportCommand::Publish { space, .. } | TransportCommand::Remove { space, .. } =
                &command
                && let Some(SpaceAccess::Editor(secret)) = self.group.client().find_access(*space)
            {
                self.relays
                    .add_signing_key(relay, secret.derive_signing_key());
            }
            let priority = match &command {
                TransportCommand::Publish { space, slot, .. }
                    if self.group.is_group_record(*space, *slot) =>
                {
                    UploadPriority::Immediate
                }
                _ => UploadPriority::AfterQuietPeriod,
            };
            self.relays.enqueue(relay, command, priority, clock);
        }
        if std::mem::take(&mut self.is_flush_due) {
            self.relays.flush();
        }
        let messages = self.relays.take_messages(clock);
        self.record_waiting_trips(clock);
        messages
    }

    /// Returns the next time at which the application must call [`Session::take_messages`] and
    /// read the status again, or `None` if nothing changes without an event. A queued upload is due
    /// then, or a trip becomes [`TripDelivery::Overdue`]. The time uses the same point as the
    /// `clock` arguments.
    pub fn next_timer_time(&self) -> Option<Duration> {
        let next_overdue_time = self
            .waiting_since
            .values()
            .map(|since| *since + CONFIRMATION_TIMEOUT)
            .filter(|time| *time > self.latest_clock)
            .min();
        [self.next_send_time(), next_overdue_time]
            .into_iter()
            .flatten()
            .min()
    }

    /// Returns the time at which the next queued upload is due, or `None` if no upload waits.
    fn next_send_time(&self) -> Option<Duration> {
        self.relays.next_send_time()
    }

    /// Ends the wait of all queued uploads. The highest rate of each relay still applies.
    ///
    /// Call this when the user can close the application soon.
    pub fn flush_uploads(&mut self) {
        self.relays.flush();
    }
}

/// The result of a relay message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayAnswer {
    /// The change that the application must save.
    pub change: SessionChange,
    /// The messages that the application must send to the same relay.
    pub messages: Vec<String>,
    /// Whether the relay ended the subscription. The application must close the connection.
    pub is_closed: bool,
}

/// Creates the ID that a device uses for its user.
fn create_user_id(environment: &mut Environment) -> UserId {
    UserId(Uuid::from_bytes(environment.create_random_bytes()))
}

/// Returns the record of a traveller, with the traveller ID as its object ID.
fn create_traveller_record(traveller: &Traveller) -> (ObjectId, PersonalRecord) {
    let object = ObjectId(traveller.id.0.into_bytes());
    (object, PersonalRecord::Traveller(traveller.clone()))
}

#[cfg(test)]
mod tests;
