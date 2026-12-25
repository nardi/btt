//! All spaces and store connections of an application.
//!
//! Contains [`Client`], which connects the ownership rules, the encryption and the reconcilers. It
//! enforces one order for each change: the application saves the change, confirms this with the
//! `confirm_storage` method, and then receives the commands for the transports. A device can
//! therefore never publish a version that it has not saved.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    reconciler::Reconciler,
    replica::{Content, CopyId, Environment, ObjectId, Replica, SlotId, Version, VersionMap},
    space::{
        Blob, BlobError, SealError, SpaceAccess, SpaceId, SpaceSecret, open_blob,
        seal_copied_version, seal_version,
    },
    transport::{TransportCommand, TransportEvent},
};

/// The number of new versions that a [`Client`] creates with one time before it uses an earlier
/// second.
pub const VERSIONS_PER_SECOND: u64 = 100;

/// The number of versions that a client created with each time, since it was created.
#[derive(Default)]
struct VersionCounter(BTreeMap<u64, u64>);

impl VersionCounter {
    /// Returns the time for the sequence of the next version. It is the latest second, up to `now`,
    /// that has fewer than [`VERSIONS_PER_SECOND`] versions.
    ///
    /// A store can have a limit on the number of blobs with one time that a new device receives.
    /// Sequences from different slots are not compared, so an earlier time has no other effect.
    fn choose_version_time(&mut self, now: u64) -> u64 {
        let time = (0..=now)
            .rev()
            .find(|time| {
                self.0
                    .get(time)
                    .is_none_or(|count| *count < VERSIONS_PER_SECOND)
            })
            .unwrap_or_default();
        *self.0.entry(time).or_default() += 1;
        time
    }
}

/// Identifies a connection to a store. The application assigns the numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnectionId(pub u32);

/// A head with its blob, as the application saves it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredHead {
    /// The copy that the version belongs to.
    pub copy: CopyId,
    /// The decrypted version.
    pub version: Version,
    /// The encrypted version.
    pub blob: Blob,
}

/// A change to the heads that the application must save.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[must_use = "The client does not publish a change that is not saved."]
pub struct StorageChange {
    /// The space that contains the changed object.
    pub space: SpaceId,
    /// The new head. It replaces a saved head in the same slot.
    pub head: StoredHead,
    /// The slots of the other saved heads that the application must delete.
    pub replaced_slots: Vec<SlotId>,
    /// The copies that the new head replaces, except for its own copy.
    pub replaced_copies: Vec<CopyId>,
}

/// The reason why the client cannot write a version.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClientError {
    /// The client has no keys for the space.
    #[error("The space is not open.")]
    SpaceNotOpen,
    /// The object has no such copy. Another device can delete a copy at any time.
    #[error("The copy does not exist anymore.")]
    CopyNotFound,
    /// Only a deleted copy can be restored.
    #[error("The copy is not deleted.")]
    CopyNotDeleted,
    /// The space already contains an object with this ID.
    #[error("The object already exists.")]
    ObjectExists,
    /// The user can only read the space.
    #[error("The object can only be viewed.")]
    ReadOnly,
    /// The version cannot be encrypted.
    #[error(transparent)]
    Seal(#[from] SealError),
}

/// A space with its heads.
struct OpenSpace {
    access: SpaceAccess,
    replica: Replica,
    /// The blob of each head.
    blobs: BTreeMap<SlotId, Blob>,
    /// The slots of the heads that the application has not saved yet.
    unsaved_slots: BTreeSet<SlotId>,
}

impl OpenSpace {
    fn secret(&self) -> Result<&SpaceSecret, ClientError> {
        match &self.access {
            SpaceAccess::Editor(secret) => Ok(secret),
            SpaceAccess::Viewer { .. } => Err(ClientError::ReadOnly),
        }
    }

    fn list_saved_heads(&self) -> impl Iterator<Item = (&Version, &Blob)> {
        self.replica
            .list_heads()
            .filter(|(_, version)| !self.unsaved_slots.contains(&version.slot))
            .filter_map(|(_, version)| Some((version, self.blobs.get(&version.slot)?)))
    }

    /// Encrypts a new version and adds it as a head.
    fn write_version(
        &mut self,
        object: ObjectId,
        based_on: VersionMap,
        content: Content,
        copy: CopyId,
        version_counter: &mut VersionCounter,
        environment: &mut Environment,
    ) -> Result<StorageChange, ClientError> {
        self.secret()?;
        let mut version_environment = Environment {
            now: version_counter.choose_version_time(environment.now),
            fill_random_bytes: &mut *environment.fill_random_bytes,
        };
        let version =
            self.replica
                .prepare_version(object, based_on, content, &mut version_environment);
        let blob = seal_version(self.secret()?, &version, environment.create_random_bytes())?;
        Ok(self
            .insert_version(version, blob, || copy)
            .expect("No head includes a version with a new sequence."))
    }

    /// Adds a version. Returns `None` if a head already includes it.
    fn insert_version(
        &mut self,
        version: Version,
        blob: Blob,
        create_copy_id: impl FnOnce() -> CopyId,
    ) -> Option<StorageChange> {
        let change = self
            .replica
            .insert_version(version.clone(), create_copy_id)?;
        let mut replaced_slots = Vec::new();
        for (_, replaced) in &change.replaced_heads {
            self.blobs.remove(&replaced.slot);
            self.unsaved_slots.remove(&replaced.slot);
            if replaced.slot != version.slot {
                replaced_slots.push(replaced.slot);
            }
        }
        self.blobs.insert(version.slot, blob.clone());
        self.unsaved_slots.insert(version.slot);
        Some(StorageChange {
            space: self.access.derive_space_id(),
            head: StoredHead {
                copy: change.copy,
                version,
                blob,
            },
            replaced_slots,
            replaced_copies: change
                .replaced_heads
                .into_iter()
                .map(|(copy, _)| copy)
                .filter(|copy| *copy != change.copy)
                .collect(),
        })
    }
}

/// The open spaces of an application and its connections to stores.
#[derive(Default)]
pub struct Client {
    spaces: BTreeMap<SpaceId, OpenSpace>,
    connections: BTreeMap<ConnectionId, Reconciler>,
    version_counter: VersionCounter,
}

impl Client {
    /// Opens a space with the heads that the application saved.
    ///
    /// If the space is already open, the heads are ignored. The access changes only from
    /// [`SpaceAccess::Viewer`] to [`SpaceAccess::Editor`].
    pub fn add_space(&mut self, access: SpaceAccess, heads: Vec<StoredHead>) {
        let space = access.derive_space_id();
        if let Some(open_space) = self.spaces.get_mut(&space) {
            if matches!(access, SpaceAccess::Editor(_)) {
                open_space.access = access;
            }
            return;
        }
        let mut open_space = OpenSpace {
            access,
            replica: Replica::default(),
            blobs: BTreeMap::new(),
            unsaved_slots: BTreeSet::new(),
        };
        for head in heads {
            open_space.blobs.insert(head.version.slot, head.blob);
            open_space.replica.restore_head(head.copy, head.version);
        }
        self.spaces.insert(space, open_space);
    }

    /// Closes a space. The stores keep its blobs.
    pub fn remove_space(&mut self, space: SpaceId) {
        self.spaces.remove(&space);
    }

    /// Lists the open spaces.
    pub fn list_spaces(&self) -> impl Iterator<Item = SpaceId> {
        self.spaces.keys().copied()
    }

    /// Returns the keys of an open space.
    pub fn find_access(&self, space: SpaceId) -> Option<&SpaceAccess> {
        Some(&self.spaces.get(&space)?.access)
    }

    /// Lists the copies in a space.
    pub fn list_copies(&self, space: SpaceId) -> impl Iterator<Item = (CopyId, &Version)> {
        self.spaces
            .get(&space)
            .into_iter()
            .flat_map(|open_space| open_space.replica.list_copies())
    }

    /// Lists the heads in a space. The list contains deletions.
    pub fn list_heads(&self, space: SpaceId) -> impl Iterator<Item = (CopyId, &Version)> {
        self.spaces
            .get(&space)
            .into_iter()
            .flat_map(|open_space| open_space.replica.list_heads())
    }

    /// Copies the selected heads of a space to another open space.
    ///
    /// The versions stay the same, so the other space recognizes later versions that are based on
    /// them, and several devices can copy the same heads. A copy keeps its [`CopyId`], unless the
    /// other space already contains a version that the head replaces. The list of changes does not
    /// contain the heads that the other space already includes.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the other space is not open, or if the user cannot edit it.
    pub fn copy_heads(
        &mut self,
        from: SpaceId,
        to: SpaceId,
        is_selected: impl Fn(&Version) -> bool,
    ) -> Result<Vec<StorageChange>, ClientError> {
        let heads: Vec<(CopyId, Version)> = self
            .list_heads(from)
            .filter(|(_, version)| is_selected(version))
            .map(|(copy, version)| (copy, version.clone()))
            .collect();
        let target = self.open_space(to)?;
        let mut changes = Vec::new();
        for (copy, version) in heads {
            let blob = seal_copied_version(target.secret()?, &version)?;
            changes.extend(target.insert_version(version, blob, || copy));
        }
        Ok(changes)
    }

    /// Creates an object. The new object has one copy, with the ID `copy`.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the user cannot edit the space, if the space already contains
    /// the object, or if the value is too large.
    pub fn create_object(
        &mut self,
        space: SpaceId,
        object: ObjectId,
        copy: CopyId,
        value: Vec<u8>,
        environment: &mut Environment,
    ) -> Result<StorageChange, ClientError> {
        let open_space = self
            .spaces
            .get_mut(&space)
            .ok_or(ClientError::SpaceNotOpen)?;
        if open_space.replica.contains_object(object) {
            return Err(ClientError::ObjectExists);
        }
        open_space.write_version(
            object,
            VersionMap::new(),
            Content::Value(value),
            copy,
            &mut self.version_counter,
            environment,
        )
    }

    /// Replaces the value of a copy, or deletes the copy.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the user cannot edit the space, if the copy does not exist, or
    /// if the value is too large.
    pub fn edit_copy(
        &mut self,
        space: SpaceId,
        copy: CopyId,
        content: Content,
        environment: &mut Environment,
    ) -> Result<StorageChange, ClientError> {
        let open_space = self
            .spaces
            .get_mut(&space)
            .ok_or(ClientError::SpaceNotOpen)?;
        let base = open_space
            .replica
            .find_copy(copy)
            .ok_or(ClientError::CopyNotFound)?;
        let (object, based_on) = (base.object, base.based_on.clone());
        open_space.write_version(
            object,
            based_on,
            content,
            copy,
            &mut self.version_counter,
            environment,
        )
    }

    /// Writes a value on top of the deletion of a copy.
    ///
    /// Use this to undo a deletion. [`Client::edit_copy`] cannot do this, because a deleted copy
    /// does not exist for it. If two devices restore the same copy before they receive the change
    /// of each other, the object has two copies.
    ///
    /// # Errors
    ///
    /// Returns a [`ClientError`] if the user cannot edit the space, if the copy is unknown or not
    /// deleted, or if the value is too large.
    pub fn restore_copy(
        &mut self,
        space: SpaceId,
        copy: CopyId,
        value: Vec<u8>,
        environment: &mut Environment,
    ) -> Result<StorageChange, ClientError> {
        let open_space = self
            .spaces
            .get_mut(&space)
            .ok_or(ClientError::SpaceNotOpen)?;
        let (_, deletion) = open_space
            .replica
            .list_heads()
            .find(|(candidate, _)| *candidate == copy)
            .ok_or(ClientError::CopyNotFound)?;
        if deletion.content != Content::Deletion {
            return Err(ClientError::CopyNotDeleted);
        }
        let (object, based_on) = (deletion.object, deletion.based_on.clone());
        open_space.write_version(
            object,
            based_on,
            Content::Value(value),
            copy,
            &mut self.version_counter,
            environment,
        )
    }

    fn open_space(&mut self, space: SpaceId) -> Result<&mut OpenSpace, ClientError> {
        self.spaces.get_mut(&space).ok_or(ClientError::SpaceNotOpen)
    }

    /// Adds a connection to a store. [`Client::list_commands`] then contains its first commands.
    pub fn add_connection(&mut self, connection: ConnectionId) {
        self.connections.insert(connection, Reconciler::default());
    }

    /// Processes an event from a transport. Returns the change that the application must save, or
    /// `None` if the heads are the same as before.
    ///
    /// An event for an unknown connection or space has no effect. The connection is removed after
    /// [`TransportEvent::Disconnected`].
    ///
    /// # Errors
    ///
    /// Returns a [`BlobError`] if the event contains a blob that the client cannot open. The client
    /// ignores such a blob, and the connection stays valid.
    pub fn receive_event(
        &mut self,
        connection: ConnectionId,
        event: &TransportEvent,
        environment: &mut Environment,
    ) -> Result<Option<StorageChange>, BlobError> {
        let Some(reconciler) = self.connections.get_mut(&connection) else {
            return Ok(None);
        };
        let mut change = None;
        match event {
            TransportEvent::Received { space, blob } => {
                let Some(open_space) = self.spaces.get_mut(space) else {
                    return Ok(None);
                };
                // Each of several stores sends the same blob, and the first copy of it is already
                // decrypted.
                let is_known = blob
                    .read_position()
                    .is_some_and(|(slot, _)| open_space.blobs.get(&slot) == Some(blob));
                if !is_known {
                    let version = open_blob(&open_space.access, blob)?;
                    change = open_space.insert_version(version, blob.clone(), || {
                        CopyId(environment.create_random_bytes())
                    });
                }
            }
            TransportEvent::Disconnected => {
                self.connections.remove(&connection);
                return Ok(None);
            }
            _ => {}
        }
        reconciler.record_event(event);
        Ok(change)
    }

    /// Permits the client to publish the head in this change. Call this only after the change is
    /// saved.
    pub fn confirm_storage(&mut self, change: &StorageChange) {
        let Some(open_space) = self.spaces.get_mut(&change.space) else {
            return;
        };
        // A later change can use the same slot, and it is not saved yet.
        let slot = change.head.version.slot;
        if open_space.blobs.get(&slot) == Some(&change.head.blob) {
            open_space.unsaved_slots.remove(&slot);
        }
    }

    /// Lists the commands that the transports must perform now. A command is in the list only once
    /// for each connection.
    ///
    /// Call this after each other method that changes the client.
    pub fn list_commands(&mut self) -> Vec<(ConnectionId, TransportCommand)> {
        let mut commands = Vec::new();
        let spaces: BTreeSet<SpaceId> = self.spaces.keys().copied().collect();
        for (connection, reconciler) in &mut self.connections {
            let subscription = reconciler.update_subscription(&spaces);
            let changes = self
                .spaces
                .iter()
                .filter(|(_, open_space)| open_space.secret().is_ok())
                .flat_map(|(space, open_space)| {
                    reconciler.list_commands(*space, open_space.list_saved_heads())
                });
            commands.extend(
                subscription
                    .into_iter()
                    .chain(changes)
                    .map(|command| (*connection, command)),
            );
        }
        commands
    }

    /// Lists the copies in a space whose latest version is in none of the connected stores, as far
    /// as this client knows. The list includes a copy if no download of the space is complete.
    /// For a space that the client can only view, only the completion of a download counts.
    pub fn list_pending_copies(&self, space: SpaceId) -> BTreeSet<CopyId> {
        let Some(open_space) = self.spaces.get(&space) else {
            return BTreeSet::new();
        };
        let can_upload = open_space.secret().is_ok();
        open_space
            .replica
            .list_heads()
            .filter(|(_, version)| {
                !self.connections.values().any(|reconciler| {
                    let uploads = can_upload.then_some(*version);
                    reconciler.has_stored_heads(space, uploads.into_iter())
                })
            })
            .map(|(copy, _)| copy)
            .collect()
    }

    /// Reports whether at least one store contains all heads in all open spaces.
    pub fn is_uploaded(&self) -> bool {
        self.connections.values().any(|reconciler| {
            self.spaces.iter().all(|(space, open_space)| {
                let heads = open_space.replica.list_heads().map(|(_, version)| version);
                reconciler.has_stored_heads(*space, heads)
                    || matches!(open_space.access, SpaceAccess::Viewer { .. })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    //! Devices with a [`Client`] each synchronize through one store in memory.

    use std::collections::BTreeMap;

    use crate::client::{
        Client, ClientError, ConnectionId, StorageChange, StoredHead, VERSIONS_PER_SECOND,
    };
    use crate::memory_store::MemoryStore;
    use crate::replica::{Content, CopyId, Environment, ObjectId};
    use crate::space::{Blob, SpaceAccess, SpaceId, SpaceSecret};
    use crate::transport::TransportEvent;

    const CONNECTION: ConnectionId = ConnectionId(0);
    const OBJECT: ObjectId = ObjectId([1; 16]);
    const COPY: CopyId = CopyId([2; 16]);

    /// A client and the heads that its application saved.
    struct Device {
        client: Client,
        saved: Vec<(SpaceId, StoredHead)>,
        number: u8,
        random_byte_count: u8,
    }

    impl Device {
        fn new(number: u8, access: &SpaceAccess) -> Self {
            let mut client = Client::default();
            client.add_space(access.clone(), Vec::new());
            client.add_connection(CONNECTION);
            Self {
                client,
                saved: Vec::new(),
                number,
                random_byte_count: 0,
            }
        }

        fn run<Output>(
            &mut self,
            operation: impl FnOnce(&mut Client, &mut Environment) -> Output,
        ) -> Output {
            let (number, count) = (self.number, &mut self.random_byte_count);
            operation(
                &mut self.client,
                &mut Environment {
                    now: 1_800_000_000,
                    fill_random_bytes: &mut |bytes| {
                        *count += 1;
                        bytes.fill(number);
                        bytes[0] = *count;
                    },
                },
            )
        }

        /// Saves a change, so that the client can publish it.
        fn save(&mut self, change: &StorageChange) {
            self.saved.retain(|(space, head)| {
                *space != change.space
                    || (head.version.slot != change.head.version.slot
                        && !change.replaced_slots.contains(&head.version.slot))
            });
            self.saved.push((change.space, change.head.clone()));
            self.client.confirm_storage(change);
        }

        fn delete_copy(&mut self, space: SpaceId) {
            let change = self.run(|client, environment| {
                client.edit_copy(space, COPY, Content::Deletion, environment)
            });
            self.save(&change.unwrap());
        }

        fn restore_copy(&mut self, space: SpaceId, value: u8) -> Result<(), ClientError> {
            let change = self.run(|client, environment| {
                client.restore_copy(space, COPY, vec![value], environment)
            })?;
            self.save(&change);
            Ok(())
        }

        /// Replaces the client with a new one that has the saved heads, like a restart.
        fn restart(&mut self, access: &SpaceAccess) {
            self.client = Client::default();
            let heads = self.saved.iter().map(|(_, head)| head.clone()).collect();
            self.client.add_space(access.clone(), heads);
            self.client.add_connection(CONNECTION);
        }

        fn receive(&mut self, connection: ConnectionId, event: &TransportEvent) {
            let change = self
                .run(|client, environment| client.receive_event(connection, event, environment));
            if let Some(change) = change.unwrap() {
                self.save(&change);
            }
        }

        /// Receives the blobs in the store, and then exchanges commands and events with the store
        /// until there are no new commands.
        fn synchronize(&mut self, store: &mut MemoryStore) {
            let spaces: Vec<SpaceId> = self.client.list_spaces().collect();
            for event in store.list_blobs(&spaces) {
                self.receive(CONNECTION, &event);
            }
            loop {
                let commands = self.client.list_commands();
                if commands.is_empty() {
                    return;
                }
                for (connection, command) in commands {
                    for event in store.perform_command(command) {
                        self.receive(connection, &event);
                    }
                }
            }
        }

        fn list_values(&self, space: SpaceId) -> Vec<Content> {
            self.client
                .list_copies(space)
                .map(|(_, version)| version.content.clone())
                .collect()
        }
    }

    fn create_access(byte: u8) -> SpaceAccess {
        SpaceAccess::Editor(SpaceSecret::from_bytes([byte; 32]))
    }

    /// Creates an object with the value 5 and saves it.
    fn create_object(device: &mut Device, space: SpaceId) {
        let change = device.run(|client, environment| {
            client.create_object(space, OBJECT, COPY, vec![5], environment)
        });
        device.save(&change.unwrap());
    }

    /// A change is published only after the application saved it.
    #[test]
    fn a_saved_object_reaches_another_device() {
        let access = create_access(3);
        let space = access.derive_space_id();
        let mut store = MemoryStore::default();
        let (mut alice, mut bob) = (Device::new(1, &access), Device::new(2, &access));
        alice.synchronize(&mut store);
        let change = alice.run(|client, environment| {
            client.create_object(space, OBJECT, COPY, vec![5], environment)
        });
        let change = change.unwrap();
        alice.synchronize(&mut store);
        assert_eq!(store.count_blobs(), 0);
        assert!(!alice.client.is_uploaded());
        alice.save(&change);
        alice.synchronize(&mut store);
        assert!(alice.client.is_uploaded());
        bob.synchronize(&mut store);
        assert_eq!(bob.list_values(space), [Content::Value(vec![5])]);
    }

    /// A client that opens a space with the saved heads has the same objects.
    #[test]
    fn a_restarted_client_edits_the_saved_heads() {
        let access = create_access(3);
        let space = access.derive_space_id();
        let mut alice = Device::new(1, &access);
        create_object(&mut alice, space);
        let heads = alice.saved.iter().map(|(_, head)| head.clone()).collect();
        let mut client = Client::default();
        client.add_space(access.clone(), heads);
        assert_eq!(client.list_spaces().collect::<Vec<_>>(), [space]);
        assert_eq!(client.find_access(space), Some(&access));
        alice.client = client;
        let change = alice.run(|client, environment| {
            client.edit_copy(space, COPY, Content::Value(vec![6]), environment)
        });
        alice.save(&change.unwrap());
        assert_eq!(alice.list_values(space), [Content::Value(vec![6])]);
        alice.client.remove_space(space);
        assert_eq!(alice.client.list_spaces().count(), 0);
    }

    /// Each operation that the client cannot perform returns its reason.
    #[test]
    fn errors_say_why_nothing_changed() {
        let access = create_access(3);
        let space = access.derive_space_id();
        let mut alice = Device::new(1, &access);
        create_object(&mut alice, space);
        let mut viewer = Device::new(2, &access.to_viewer());
        let create = |device: &mut Device, space: SpaceId| {
            device.run(|client, environment| {
                client.create_object(space, OBJECT, COPY, vec![5], environment)
            })
        };
        assert_eq!(create(&mut alice, space), Err(ClientError::ObjectExists));
        assert_eq!(create(&mut viewer, space), Err(ClientError::ReadOnly));
        assert_eq!(
            create(&mut viewer, SpaceId([9; 32])),
            Err(ClientError::SpaceNotOpen)
        );
        let result = alice.run(|client, environment| {
            client.edit_copy(space, CopyId([9; 16]), Content::Deletion, environment)
        });
        assert_eq!(result, Err(ClientError::CopyNotFound));
    }

    /// The versions of a space can move to another space, for example after a change of keys.
    #[test]
    fn copied_heads_keep_their_copy_ids() {
        let (old, new) = (create_access(3), create_access(4));
        let (from, to) = (old.derive_space_id(), new.derive_space_id());
        let mut alice = Device::new(1, &old);
        create_object(&mut alice, from);
        alice.client.add_space(new, Vec::new());
        for change in alice.client.copy_heads(from, to, |_| true).unwrap() {
            alice.save(&change);
        }
        assert_eq!(
            alice.client.list_copies(to).map(|(copy, _)| copy).next(),
            Some(COPY)
        );
        assert_eq!(alice.client.list_heads(to).count(), 1);
        assert_eq!(alice.client.copy_heads(from, to, |_| true), Ok(Vec::new()));
    }

    /// A blob that the client cannot open has no effect on the heads.
    #[test]
    fn a_damaged_blob_is_reported() {
        let access = create_access(3);
        let mut alice = Device::new(1, &access);
        let event = TransportEvent::Received {
            space: access.derive_space_id(),
            blob: Blob(vec![1; 100]),
        };
        let result =
            alice.run(|client, environment| client.receive_event(CONNECTION, &event, environment));
        assert!(result.is_err());
        assert_eq!(alice.client.list_heads(access.derive_space_id()).count(), 0);
    }

    /// A deleted copy can get a value again, also after a restart.
    #[test]
    fn a_restored_copy_reaches_another_device() {
        let access = create_access(3);
        let space = access.derive_space_id();
        let mut store = MemoryStore::default();
        let (mut alice, mut bob) = (Device::new(1, &access), Device::new(2, &access));
        create_object(&mut alice, space);
        assert_eq!(
            alice.restore_copy(space, 6),
            Err(ClientError::CopyNotDeleted)
        );
        alice.delete_copy(space);
        alice.synchronize(&mut store);
        bob.synchronize(&mut store);
        assert_eq!(bob.list_values(space), []);

        alice.restart(&access);
        assert_eq!(alice.restore_copy(space, 6), Ok(()));
        alice.synchronize(&mut store);
        bob.synchronize(&mut store);
        assert_eq!(alice.list_values(space), [Content::Value(vec![6])]);
        assert_eq!(bob.list_values(space), [Content::Value(vec![6])]);
    }

    /// Restores on two devices are simultaneous edits, so no value is lost.
    #[test]
    fn two_restores_at_the_same_time_become_two_copies() {
        let access = create_access(3);
        let space = access.derive_space_id();
        let mut store = MemoryStore::default();
        let (mut alice, mut bob) = (Device::new(1, &access), Device::new(2, &access));
        create_object(&mut alice, space);
        alice.delete_copy(space);
        alice.synchronize(&mut store);
        bob.synchronize(&mut store);

        // Each device has its own ID for the deleted copy.
        let (copy, _) = bob.client.list_heads(space).next().unwrap();
        assert_eq!(alice.restore_copy(space, 6), Ok(()));
        let change =
            bob.run(|client, environment| client.restore_copy(space, copy, vec![7], environment));
        bob.save(&change.unwrap());
        alice.synchronize(&mut store);
        bob.synchronize(&mut store);
        alice.synchronize(&mut store);
        for device in [alice, bob] {
            let mut values = device.list_values(space);
            values.sort_by_key(|content| format!("{content:?}"));
            assert_eq!(values, [Content::Value(vec![6]), Content::Value(vec![7])]);
        }
    }

    /// The client uses an earlier second for each further group of versions in one second.
    #[test]
    fn many_versions_in_one_second_have_several_sequences() {
        let access = create_access(3);
        let space = access.derive_space_id();
        let mut client = Client::default();
        client.add_space(access, Vec::new());
        let mut random_byte_count: u64 = 0;
        let mut environment = Environment {
            now: 1_800_000_000,
            fill_random_bytes: &mut |bytes| {
                random_byte_count += 1;
                bytes.fill(0);
                bytes[..8].copy_from_slice(&random_byte_count.to_be_bytes());
            },
        };
        let create = |client: &mut Client, environment: &mut Environment| {
            let id = environment.create_random_bytes();
            let change =
                client.create_object(space, ObjectId(id), CopyId(id), vec![7], environment);
            change.unwrap().head.version.sequence.0
        };
        let mut version_counts = BTreeMap::new();
        for _ in 0..=2 * VERSIONS_PER_SECOND {
            *version_counts
                .entry(create(&mut client, &mut environment))
                .or_insert(0) += 1;
        }
        assert_eq!(
            version_counts,
            BTreeMap::from([
                (1_799_999_998, 1),
                (1_799_999_999, VERSIONS_PER_SECOND),
                (1_800_000_000, VERSIONS_PER_SECOND),
            ])
        );

        // A later operation does not add versions to the full seconds.
        environment.now += 1;
        for _ in 0..VERSIONS_PER_SECOND {
            assert_eq!(create(&mut client, &mut environment), 1_800_000_001);
        }
        assert_eq!(create(&mut client, &mut environment), 1_799_999_998);
    }

    /// An application can save a change and its head in any `serde` format.
    #[test]
    fn a_saved_change_can_be_read_again() {
        let access = create_access(3);
        let mut alice = Device::new(1, &access);
        let change = alice.run(|client, environment| {
            client.create_object(access.derive_space_id(), OBJECT, COPY, vec![5], environment)
        });
        let change: StorageChange = change.unwrap();
        let bytes = postcard::to_stdvec(&change).unwrap();
        assert_eq!(postcard::from_bytes(&bytes), Ok(change.clone()));
        let head: StoredHead = change.head;
        let bytes = postcard::to_stdvec(&head).unwrap();
        assert_eq!(postcard::from_bytes(&bytes), Ok(head));
    }
}
