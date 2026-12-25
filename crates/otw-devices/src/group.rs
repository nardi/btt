//! The group of devices of one user.
//!
//! Contains [`DeviceGroup`]. Each device of a group knows the same
//! [`KeyChange`](crate::KeyChange)s, and the keys of all private data depend on them. A device
//! therefore needs only the new key changes to find the private data again after another device
//! replaced the keys.
//!
//! Each method that changes something returns a [`GroupChange`]. The application performs these
//! steps for each change:
//!
//! 1. It saves the change in one transaction.
//! 2. It confirms to the [`DeviceGroup`] that the change is saved.
//! 3. It sends the commands that the client of the group lists to the stores.

use std::collections::{BTreeMap, BTreeSet};

use otw::{
    Client, ClientError, ConnectionId, Content, CopyId, Environment, ObjectId, Sequence, SlotId,
    SpaceAccess, SpaceId, StorageChange, StoredHead, TransportEvent,
};

use crate::{
    keys::{DeviceId, DeviceKeys, derive_current_secret},
    record::{AppRecord, DeviceRecord, GroupRecord, LinkedSpace},
};

mod pairing;
mod spaces;

/// The data that the application must save in one transaction.
#[derive(Clone, Debug, PartialEq)]
#[must_use = "The group does not publish a change that is not saved."]
pub struct GroupChange<R: AppRecord> {
    /// What the application must do with the saved keys.
    pub keys: KeyUpdate,
    /// The changed heads, in this order.
    pub heads: Vec<StorageChange>,
    /// The spaces whose heads must be deleted, after [`GroupChange::heads`] is applied.
    pub closed_spaces: Vec<SpaceId>,
    /// Whether this device left its group.
    pub membership: MembershipUpdate<R>,
}

impl<R: AppRecord> Default for GroupChange<R> {
    fn default() -> Self {
        Self {
            keys: KeyUpdate::Unchanged,
            heads: Vec::new(),
            closed_spaces: Vec::new(),
            membership: MembershipUpdate::Unchanged,
        }
    }
}

/// How the keys of the device changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyUpdate {
    /// The keys are the same as before.
    Unchanged,
    /// The device has these new keys.
    Replaced(DeviceKeys),
    /// The device has no keys now.
    Deleted,
}

/// Whether the device left its group.
#[derive(Clone, Debug, PartialEq)]
pub enum MembershipUpdate<R: AppRecord> {
    /// The device did not leave a group.
    Unchanged,
    /// The device left its group, for example because another device unpaired it.
    Left {
        /// The records of the application that the device held. The group no longer contains
        /// them, so an application that has no other copy must create them again. An object with
        /// simultaneous edits has several entries. Each space can contain an object ID only once,
        /// so the application must assign new IDs to the other entries.
        released_records: Vec<(ObjectId, R)>,
        /// The devices of the group that the device left.
        devices: BTreeMap<DeviceId, DeviceRecord<R::Profile>>,
    },
}

/// A record of the application in a personal space.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordCopy<R> {
    /// The personal space that contains the record.
    pub space: SpaceId,
    /// The copy of the object. Simultaneous edits make several copies.
    pub copy: CopyId,
    /// The object of the record.
    pub object: ObjectId,
    /// The slot of the current version.
    pub slot: SlotId,
    /// The sequence of the current version.
    pub sequence: Sequence,
    /// The record.
    pub record: R,
}

/// The reason why the group cannot perform an action.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum GroupError {
    /// The pairing code is from this device.
    #[error("This is the pairing code of this device.")]
    OwnPairingCode,
    /// The user unpaired the device that created the pairing code.
    #[error("The device that created the pairing code was unpaired.")]
    UnpairedDevice,
    /// The record contains a value that JSON does not support.
    #[error("The record cannot be encoded.")]
    UnsupportedRecord,
    /// The object cannot be saved.
    #[error(transparent)]
    Client(#[from] ClientError),
}

/// The keys of a device and the spaces that they give access to.
pub struct DeviceGroup<R: AppRecord> {
    client: Client,
    keys: Option<DeviceKeys>,
    /// The personal space of this device and those of all paired devices. The key is the base
    /// secret, which stays the same when the user unpairs a device.
    personal_spaces: BTreeMap<[u8; 32], SpaceId>,
    /// The spaces where another group of devices receives the key changes of this group.
    pairing_spaces: BTreeSet<SpaceId>,
    /// The spaces that this device has in common with one other device.
    device_spaces: BTreeMap<SpaceId, DeviceId>,
    /// The linked space of each record that has one.
    linked_spaces: BTreeMap<CopyId, SpaceId>,
    record_type: std::marker::PhantomData<R>,
}

impl<R: AppRecord> Default for DeviceGroup<R> {
    fn default() -> Self {
        Self {
            client: Client::default(),
            keys: None,
            personal_spaces: BTreeMap::new(),
            pairing_spaces: BTreeSet::new(),
            device_spaces: BTreeMap::new(),
            linked_spaces: BTreeMap::new(),
            record_type: std::marker::PhantomData,
        }
    }
}

impl<R: AppRecord> DeviceGroup<R> {
    /// Opens the spaces that the device saved.
    ///
    /// The group calls `load_heads` for each space that it opens, because the records in one space
    /// determine the other spaces. The function returns the saved heads of the space with these
    /// keys.
    pub fn restore(
        keys: Option<DeviceKeys>,
        mut load_heads: impl FnMut(&SpaceAccess) -> Vec<StoredHead>,
    ) -> Self {
        let mut group = Self {
            keys,
            ..Self::default()
        };
        // The saved heads are complete, so the group has nothing to change.
        group.open_recorded_spaces(&mut load_heads, &mut GroupChange::default());
        group
    }

    /// Returns the keys of the device, or `None` if it has none.
    pub fn keys(&self) -> Option<&DeviceKeys> {
        self.keys.as_ref()
    }

    /// Returns the client that contains all open spaces.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Returns the client, to connect stores and to edit linked spaces.
    ///
    /// The group closes each space that no record gives access to when it changes its spaces.
    pub fn client_mut(&mut self) -> &mut Client {
        &mut self.client
    }

    /// Permits the client to publish the heads in a change. Call this only after the change is
    /// saved.
    pub fn confirm_storage(&mut self, change: &GroupChange<R>) {
        for head in &change.heads {
            self.client.confirm_storage(head);
        }
    }

    /// Returns the keys of the linked space of a record, with the key changes of this group.
    pub fn derive_linked_access(&self, linked: &LinkedSpace) -> SpaceAccess {
        match linked {
            LinkedSpace::FixedKeys(access) => access.clone(),
            LinkedSpace::FollowingKeyChanges(base) => SpaceAccess::Editor(match &self.keys {
                Some(keys) => derive_current_secret(base, &keys.key_changes),
                None => base.clone(),
            }),
        }
    }

    /// Returns the open personal space of this device, or `None` if it has no keys.
    pub fn find_own_space(&self) -> Option<SpaceId> {
        let base = self.keys.as_ref()?.personal_secret.to_bytes();
        self.personal_spaces.get(&base).copied()
    }

    /// Returns the other device of a space that only two devices can open, or `None` for another
    /// space.
    pub fn find_device_of_space(&self, space: SpaceId) -> Option<DeviceId> {
        self.device_spaces.get(&space).copied()
    }

    /// Returns the open linked space of the record with this copy ID.
    pub fn find_linked_space(&self, copy: CopyId) -> Option<SpaceId> {
        self.linked_spaces.get(&copy).copied()
    }

    /// Lists the records of the application in all personal spaces.
    pub fn list_records(&self) -> impl Iterator<Item = RecordCopy<R>> {
        self.personal_spaces.values().flat_map(|&space| {
            self.list_records_in(space)
                .filter_map(move |(copy, version, record)| match record {
                    GroupRecord::App(record) => Some(RecordCopy {
                        space,
                        copy,
                        object: version.object,
                        slot: version.slot,
                        sequence: version.sequence,
                        record,
                    }),
                    _ => None,
                })
        })
    }

    /// Adds a record to the personal space of this device.
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if the device has no keys, if the personal space already contains
    /// the object, or if the record cannot be encoded.
    pub fn create_record(
        &mut self,
        object: ObjectId,
        record: R,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        self.create_records(vec![(object, record)], environment)
    }

    /// Adds records to the personal space of this device.
    ///
    /// The group updates its spaces one time, after the last record. Use it for many records,
    /// because the time of one update increases with the number of records.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`DeviceGroup::create_record`]. The changes of the records before
    /// the error are then not available, so the application must restore the group.
    pub fn create_records(
        &mut self,
        records: Vec<(ObjectId, R)>,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        let space = self.find_personal_space()?;
        // The search for duplicates can be limited to the object of a single record.
        let selected = match records.as_slice() {
            [(object, _)] => Some(*object),
            _ => None,
        };
        let mut has_linked_space = false;
        for (object, record) in records {
            has_linked_space |= record.linked_space().is_some();
            let record = GroupRecord::App(record);
            self.write_record_in(space, &record, object, environment, &mut change)?;
        }
        if has_linked_space {
            self.update_spaces(environment, &mut change)?;
        } else {
            self.remove_identical_records(selected, environment, &mut change)?;
        }
        Ok(change)
    }

    /// Writes a new value of a record.
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if the copy does not exist or the record cannot be encoded.
    pub fn edit_record(
        &mut self,
        space: SpaceId,
        copy: CopyId,
        record: R,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        let (object, had_linked_space) = self.find_record(space, copy)?;
        let changes_spaces = had_linked_space || record.linked_space().is_some();
        let value = encode(&GroupRecord::App(record))?;
        change.heads.push(self.client.edit_copy(
            space,
            copy,
            Content::Value(value),
            environment,
        )?);
        self.finish_record_change(changes_spaces, object, environment, &mut change)?;
        Ok(change)
    }

    /// Deletes a record.
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if the copy does not exist.
    pub fn remove_record(
        &mut self,
        space: SpaceId,
        copy: CopyId,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        let (object, had_linked_space) = self.find_record(space, copy)?;
        change.heads.push(
            self.client
                .edit_copy(space, copy, Content::Deletion, environment)?,
        );
        self.finish_record_change(had_linked_space, object, environment, &mut change)?;
        Ok(change)
    }

    /// Writes a record on top of its deletion, to undo [`DeviceGroup::remove_record`].
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if the copy is not deleted or the record cannot be encoded.
    pub fn restore_record(
        &mut self,
        space: SpaceId,
        copy: CopyId,
        record: R,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        let has_linked_space = record.linked_space().is_some();
        let value = encode(&GroupRecord::App(record))?;
        let head = self.client.restore_copy(space, copy, value, environment)?;
        let object = head.head.version.object;
        change.heads.push(head);
        self.finish_record_change(has_linked_space, object, environment, &mut change)?;
        Ok(change)
    }

    /// Passes an event of a store to the client. If a group record or a record with a linked space
    /// changed, the group then opens and closes spaces.
    ///
    /// Returns `None` if there is nothing to save. The group ignores a blob that it cannot open,
    /// which is from a newer app or from a person without the key.
    pub fn receive_event(
        &mut self,
        connection: ConnectionId,
        event: &TransportEvent,
        environment: &mut Environment,
    ) -> Option<GroupChange<R>> {
        let storage = self
            .client
            .receive_event(connection, event, environment)
            .ok()??;
        let space = storage.space;
        // A record of the application without a linked space has no effect on the other spaces.
        let unlinked_object = match &storage.head.version.content {
            Content::Value(value) if !self.linked_spaces.contains_key(&storage.head.copy) => {
                match GroupRecord::<R>::decode(value) {
                    Some(GroupRecord::App(record)) if record.linked_space().is_none() => {
                        Some(storage.head.version.object)
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let mut change = GroupChange::default();
        change.heads.push(storage);
        if self.contains_records(space) {
            // An update writes only small records and deletions in spaces that the user can edit,
            // so it cannot fail.
            match unlinked_object {
                Some(object) => {
                    self.remove_identical_records(Some(object), environment, &mut change)
                }
                None => self.update_spaces(environment, &mut change),
            }
            .ok();
        }
        Some(change)
    }

    /// Reports whether another device needs the head in this slot to pair or to unpair, so that
    /// the application can upload it first.
    pub fn is_group_record(&self, space: SpaceId, slot: SlotId) -> bool {
        if self.device_spaces.contains_key(&space) || self.pairing_spaces.contains(&space) {
            return true;
        }
        self.personal_spaces.values().any(|open| *open == space)
            && self
                .client
                .list_heads(space)
                .filter(|(_, version)| version.slot == slot)
                .any(|(_, version)| match &version.content {
                    Content::Value(value) => !matches!(
                        GroupRecord::<R>::decode(value),
                        Some(GroupRecord::App(_)) | None
                    ),
                    Content::Deletion => false,
                })
    }
}

/// Encodes a record as the value of an object.
fn encode<R: AppRecord>(record: &GroupRecord<R>) -> Result<Vec<u8>, GroupError> {
    record.encode().map_err(|_| GroupError::UnsupportedRecord)
}
#[cfg(test)]
mod tests {
    //! Devices with books synchronize through one store in memory, and the user pairs and unpairs
    //! them.

    use std::collections::BTreeSet;
    use std::ops::RangeInclusive;

    use otw::{Environment, ObjectId, SpaceAccess};

    use crate::group::{
        DeviceGroup, GroupChange, GroupError, KeyUpdate, MembershipUpdate, RecordCopy,
    };
    use crate::group_testing::{CONNECTION, DEVICE_NAMES, TestRecord, World};

    /// A change reports the new keys, and the application saves them.
    #[test]
    fn the_change_that_creates_keys_contains_them() {
        let mut group: DeviceGroup<TestRecord> = DeviceGroup::default();
        let mut environment = Environment {
            now: 1,
            fill_random_bytes: &mut |bytes| bytes.fill(7),
        };
        let change: GroupChange<TestRecord> = group.create_keys(&mut environment).unwrap();
        assert_eq!(
            change.keys,
            KeyUpdate::Replaced(group.keys().unwrap().clone())
        );
        assert_eq!(change.membership, MembershipUpdate::Unchanged);
        let second_change = group.create_keys(&mut environment).unwrap();
        assert_eq!(second_change, GroupChange::default());
    }

    /// A device that was offline during its unpairing leaves its group when it pairs again.
    #[test]
    fn an_unpaired_device_leaves_before_it_joins_again() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        world.synchronize();
        world.set_online(1, false);
        world.unpair(0, 1);
        let code = world.show_pairing_code(0);
        let unpaired_device = world.find_device_id(1);
        world.act(1, |group, environment| {
            let change = group.pair(&code, "Phone", World::create_profile(1), environment)?;
            let MembershipUpdate::Left {
                released_records,
                devices,
            } = &change.membership
            else {
                panic!("The device did not leave its group.");
            };
            assert_eq!(released_records[0].1, TestRecord::Book("Emma".into()));
            assert_eq!(devices.len(), 2);
            Ok(change)
        });
        assert_ne!(world.find_device_id(1), unpaired_device);
    }

    /// A device without keys opens no space and cannot save a record.
    #[test]
    fn a_device_without_keys_has_no_spaces() {
        let mut world = World::new(1);
        let result = world.try_act(0, |group, environment| {
            group.create_record(ObjectId([1; 16]), TestRecord::Book("A".into()), environment)
        });
        assert_eq!(result, Err(otw::ClientError::SpaceNotOpen.into()));
        let group = &world.devices[0].group;
        assert_eq!(group.client().list_spaces().count(), 0);
        assert_eq!(group.create_pairing_code(), None);
        assert_eq!(group.find_own_device_id(), None);
    }

    /// One call adds several records, and they reach the paired devices.
    #[test]
    fn records_that_are_added_together_reach_the_paired_devices() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.act(0, |group, environment| {
            let records = ["Emma", "Persuasion"].map(|title| {
                let object = ObjectId(environment.create_random_bytes());
                (object, TestRecord::Book(title.into()))
            });
            group.create_records(records.to_vec(), environment)
        });
        world.synchronize();
        assert_eq!(world.list_titles(1), ["Emma", "Persuasion"]);
    }

    /// One pairing connects all devices of the two groups.
    #[test]
    fn one_pairing_connects_all_devices_and_all_records() {
        let mut world = World::new(4);
        for (device, name) in DEVICE_NAMES.into_iter().enumerate().take(4) {
            world.show_pairing_code(device);
            world.add_book(device, name);
        }
        world.pair(0, 1);
        world.pair(2, 3);
        world.synchronize();
        world.pair(1, 2);
        world.synchronize();
        for device in 0..4 {
            assert_eq!(
                world.list_titles(device),
                ["Desktop", "Laptop", "Phone", "Tablet"]
            );
            assert_eq!(world.list_paired_devices(device).len(), 3);
        }
    }

    /// The name of a new device arrives after its personal space.
    #[test]
    fn a_new_device_is_unnamed_until_its_record_arrives() {
        let mut world = World::new(2);
        world.pair(0, 1);
        assert_eq!(world.devices[1].group.count_unnamed_devices(), 1);
        world.synchronize();
        assert_eq!(world.devices[1].group.count_unnamed_devices(), 0);
        // The two devices have one space that other devices cannot open.
        let group = &world.devices[0].group;
        let paired_devices: Vec<_> = group
            .client()
            .list_spaces()
            .filter_map(|space| group.find_device_of_space(space))
            .collect();
        assert_eq!(paired_devices, [world.find_device_id(1)]);
        assert_eq!(world.list_paired_devices(0), ["Phone"]);
        assert_eq!(world.list_paired_devices(1), ["Laptop"]);
    }

    /// A new name and a new profile reach the paired devices.
    #[test]
    fn a_new_device_name_reaches_the_paired_devices() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.synchronize();
        let mut profile = World::create_profile(0);
        profile.owner = "Alice".into();
        world.act(0, |group, environment| {
            group.rename_device("Work laptop", profile.clone(), environment)
        });
        world.synchronize();
        assert_eq!(world.list_paired_devices(1), ["Work laptop"]);
        let devices = world.devices[1].group.list_devices();
        assert_eq!(devices[&world.find_device_id(0)].profile, profile);
    }

    /// The group refuses a code and does not change.
    #[test]
    fn a_device_refuses_its_own_code_and_the_code_of_an_unpaired_device() {
        let mut world = World::new(2);
        let own_code = world.show_pairing_code(0);
        assert_eq!(
            world.try_pair(0, &own_code),
            Err(GroupError::OwnPairingCode)
        );
        world.pair(0, 1);
        world.synchronize();
        let code = world.show_pairing_code(1);
        world.unpair(0, 1);
        assert_eq!(world.try_pair(0, &code), Err(GroupError::UnpairedDevice));
    }

    /// A restart opens the same spaces from the saved heads, without a store.
    #[test]
    fn a_restored_group_has_the_same_records_and_spaces() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        let shelf = TestRecord::Shelf(world.create_secret());
        world.create_linked_record(0, shelf.clone(), b"Fiction");
        world.synchronize();
        let copy = world.find_copy(1, &shelf);
        let group = &world.devices[1].group;
        let records: Vec<_> = group.list_records().collect();
        let spaces: BTreeSet<_> = group.client().list_spaces().collect();
        world.restart(1);
        let group = &world.devices[1].group;
        assert_eq!(group.list_records().collect::<Vec<_>>(), records);
        assert_eq!(
            group.client().list_spaces().collect::<BTreeSet<_>>(),
            spaces
        );
        let space = group.find_linked_space(copy).unwrap();
        assert_eq!(world.list_values(1, space), [b"Fiction"]);
        let commands = world.devices[1].group.client_mut().list_commands();
        let subscription = commands.first().map(|(connection, _)| *connection);
        assert_eq!(subscription, Some(CONNECTION));
    }

    /// A record can be edited, deleted and written again.
    #[test]
    fn a_deleted_record_can_be_restored() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        world.synchronize();
        world.rename_book(1, "Emma", "Persuasion");
        world.synchronize();
        let copy: RecordCopy<TestRecord> = world.devices[0].group.list_records().next().unwrap();
        // The other device has another copy ID for the same copy.
        let other_copy = world.devices[1].group.list_records().next().unwrap();
        world.act(0, |group, environment| {
            group.remove_record(copy.space, copy.copy, environment)
        });
        world.synchronize();
        assert_eq!(world.list_titles(1), [""; 0]);
        let result = world.try_act(1, |group, environment| {
            group.remove_record(other_copy.space, other_copy.copy, environment)
        });
        assert_eq!(result, Err(otw::ClientError::CopyNotFound.into()));
        world.act(1, |group, environment| {
            let record = other_copy.record.clone();
            group.restore_record(other_copy.space, other_copy.copy, record, environment)
        });
        world.synchronize();
        assert_eq!(world.list_titles(0), ["Persuasion"]);
    }

    /// The slots with device records are group records, and the slots with books are not.
    #[test]
    fn only_records_of_the_group_are_group_records() {
        let mut world = World::new(1);
        world.show_pairing_code(0);
        world.add_book(0, "Emma");
        let group = &world.devices[0].group;
        let book = group.list_records().next().unwrap();
        assert!(!group.is_group_record(book.space, book.slot));
        let device_slots = group
            .client()
            .list_heads(book.space)
            .filter(|(_, version)| version.slot != book.slot)
            .filter(|(_, version)| group.is_group_record(book.space, version.slot))
            .count();
        assert_eq!(device_slots, 1);
    }

    /// An unpaired device releases its records, and it receives no later changes.
    #[test]
    fn an_unpaired_device_releases_its_records() {
        let mut world = World::new(3);
        world.pair(0, 1);
        world.pair(0, 2);
        world.add_book(0, "Emma");
        world.synchronize();
        world.unpair(0, 1);
        world.synchronize();
        assert!(world.devices[1].group.keys().is_none());
        assert!(world.devices[1].storage.heads.is_empty());
        assert_eq!(world.devices[1].storage.released_records.len(), 1);
        world.rename_book(2, "Emma", "Persuasion");
        world.synchronize();
        assert_eq!(world.list_titles(0), ["Persuasion"]);
        assert_eq!(world.list_titles(1), ["Emma"]);
        assert_eq!(world.list_paired_devices(0), ["Tablet"]);
        assert_eq!(world.list_paired_devices(2), ["Laptop"]);
    }

    /// The application writes the released records again, and the group removes the duplicates.
    #[test]
    fn a_device_that_is_paired_again_has_no_duplicates() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        world.synchronize();
        world.unpair(0, 1);
        world.synchronize();
        world.pair(0, 1);
        world.synchronize();
        for device in 0..2 {
            assert_eq!(world.list_titles(device), ["Emma"]);
        }
    }

    /// An unpairing moves a linked space that follows the key changes, and not a space with fixed
    /// keys.
    #[test]
    fn an_unpairing_replaces_the_keys_of_linked_spaces() {
        let mut world = World::new(3);
        world.pair(0, 1);
        world.pair(0, 2);
        world.synchronize();
        let shelf = TestRecord::Shelf(world.create_secret());
        let loaned = SpaceAccess::Editor(world.create_secret());
        let loan = TestRecord::Loan(loaned.clone());
        world.create_linked_record(0, shelf.clone(), b"Fiction");
        world.create_linked_record(0, loan.clone(), b"Emma");
        world.synchronize();
        let find_space = |world: &World, device: usize, record: &TestRecord| {
            let copy = world.find_copy(device, record);
            world.devices[device].group.find_linked_space(copy).unwrap()
        };
        let shelf_before = find_space(&world, 2, &shelf);
        world.unpair(0, 1);
        world.synchronize();
        for device in [0, 2] {
            let shelf_space = find_space(&world, device, &shelf);
            assert_ne!(shelf_space, shelf_before);
            assert_eq!(world.list_values(device, shelf_space), [b"Fiction"]);
            assert_eq!(find_space(&world, device, &loan), loaned.derive_space_id());
        }
        let spaces = world.devices[1].group.client().list_spaces().count();
        assert_eq!(spaces, 0);
    }

    /// A device that was offline during an unpairing keeps its edits.
    #[test]
    fn an_offline_device_receives_the_new_keys_later_and_loses_no_edit() {
        let mut world = World::new(3);
        world.pair(0, 1);
        world.pair(0, 2);
        world.add_book(0, "Emma");
        world.add_book(0, "Kim");
        world.synchronize();
        world.set_online(1, false);
        world.unpair(0, 2);
        world.rename_book(0, "Emma", "Emma by Alice");
        world.synchronize();
        world.rename_book(1, "Emma", "Emma by Bob");
        world.add_book(1, "Dune");
        world.restart(1);
        world.rename_book(1, "Kim", "Ulysses");
        // The device that created the new keys does not have to be online.
        world.set_online(0, false);
        world.set_online(1, true);
        world.set_online(0, true);
        for device in [0, 1] {
            assert_eq!(
                world.list_titles(device),
                ["Dune", "Emma by Alice", "Emma by Bob", "Ulysses"]
            );
        }
        assert_eq!(world.list_titles(2), ["Emma", "Kim"]);
    }

    /// The key changes of two unpairings add up.
    #[test]
    fn devices_that_unpair_two_devices_at_the_same_time_stay_connected() {
        let mut world = World::new(4);
        for device in 1..4 {
            world.pair(0, device);
        }
        world.add_book(0, "Emma");
        world.synchronize();
        world.unpair(0, 2);
        world.unpair(1, 3);
        world.synchronize();
        world.rename_book(1, "Emma", "Persuasion");
        world.synchronize();
        assert_eq!(world.list_titles(0), ["Persuasion"]);
        assert_eq!(world.list_paired_devices(0), ["Phone"]);
        assert_eq!(world.list_paired_devices(1), ["Laptop"]);
        for device in [2, 3] {
            assert_eq!(world.list_titles(device), ["Emma"]);
            assert_eq!(world.list_paired_devices(device), [""; 0]);
        }
    }

    /// The group of an unpaired device can pair with it again before the device knows that it was
    /// unpaired.
    #[test]
    fn a_lost_device_that_is_paired_again_before_it_was_online_is_connected() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        world.synchronize();
        world.set_online(1, false);
        world.unpair(0, 1);
        world.synchronize();
        world.pair(0, 1);
        world.set_online(1, true);
        world.rename_book(1, "Emma", "Persuasion");
        world.synchronize();
        assert_eq!(world.list_titles(0), ["Persuasion"]);
        assert_eq!(world.list_paired_devices(0), ["Phone"]);
    }

    /// The device that reads the code can have more, fewer or other key changes.
    #[test]
    fn groups_with_different_key_changes_become_one_group() {
        for (showing_group, scanning_group) in [(true, false), (false, true), (true, true)] {
            let mut world = World::new(6);
            world.pair(0, 1);
            world.pair(2, 3);
            world.add_book(0, "Emma");
            world.add_book(2, "Kim");
            for (is_changed, device, removed) in [(showing_group, 0, 4), (scanning_group, 2, 5)] {
                if is_changed {
                    world.pair(device, removed);
                    world.synchronize();
                    world.unpair(device, removed);
                }
            }
            world.synchronize();
            // The code reaches one device of each group, and the others are offline.
            world.set_online(0, false);
            world.set_online(3, false);
            world.pair(1, 2);
            world.synchronize();
            world.set_online(0, true);
            world.set_online(3, true);
            world.rename_book(3, "Emma", "Persuasion");
            world.synchronize();
            for device in 0..4 {
                assert_eq!(world.list_titles(device), ["Kim", "Persuasion"]);
                assert_eq!(world.list_paired_devices(device).len(), 3);
            }
            world.unpair(3, 0);
            world.synchronize();
            world.rename_book(1, "Kim", "Dune");
            world.synchronize();
            assert_eq!(world.list_titles(0), ["Kim", "Persuasion"]);
            for device in 1..4 {
                assert_eq!(world.list_titles(device), ["Dune", "Persuasion"]);
                assert_eq!(world.list_paired_devices(device).len(), 2);
            }
        }
    }

    /// A code that was read after its device replaced the keys still connects.
    #[test]
    fn a_device_can_be_paired_again_after_an_unpairing_during_its_pairing() {
        let mut world = World::new(3);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        world.show_pairing_code(2);
        world.add_book(2, "Kim");
        world.synchronize();
        // The first device replaces its keys before it receives the record of the third device.
        let code = world.show_pairing_code(0);
        world.unpair(0, 1);
        world.try_pair(2, &code).unwrap();
        world.synchronize();
        assert_eq!(world.list_titles(0), ["Emma"]);
        world.pair(0, 2);
        world.synchronize();
        for device in [0, 2] {
            assert_eq!(world.list_titles(device), ["Emma", "Kim"]);
        }
        assert_eq!(world.list_paired_devices(0), ["Tablet"]);
        assert_eq!(world.list_paired_devices(2), ["Laptop"]);
    }

    /// Performs random actions on the devices of one user, who pairs and unpairs them. No device
    /// loses a book.
    ///
    /// If all devices are online during each pairing, the devices also agree about the pairings,
    /// and paired devices have the same books.
    fn check_random_unpairings(histories: RangeInclusive<u64>, completes_pairings: bool) {
        for history in histories {
            let mut world = World::new(4);
            world.random_state = history;
            let mut choices = history;
            let mut choose = |limit: u64| {
                choices = choices
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                usize::try_from((choices >> 33) % limit).unwrap()
            };
            let mut last_titles = BTreeSet::new();
            for step in 0..50 {
                let device = choose(4);
                let other = (device + 1 + choose(3)) % 4;
                // A device without keys cannot edit its released books.
                let titles: Vec<String> = world.devices[device]
                    .group
                    .list_records()
                    .filter_map(|copy| match copy.record {
                        TestRecord::Book(title) => Some(title),
                        TestRecord::Shelf(_) | TestRecord::Loan(_) => None,
                    })
                    .collect();
                let title =
                    (!titles.is_empty()).then(|| titles[choose(titles.len() as u64)].clone());
                let new_title = format!("Book {step}");
                match (choose(8), title) {
                    (0, _) if world.devices[device].group.keys().is_some() => {
                        world.add_book(device, &new_title);
                        last_titles.insert(new_title);
                    }
                    (1, _) => world.restart(device),
                    (2, _) => world.devices[device].is_online ^= true,
                    (3 | 4, _) => {
                        if completes_pairings {
                            world.synchronize_all();
                        }
                        let code = world.show_pairing_code(device);
                        let result = world.try_pair(other, &code);
                        assert!(matches!(result, Ok(()) | Err(GroupError::UnpairedDevice)));
                        if completes_pairings {
                            world.synchronize_all();
                        }
                    }
                    (5, _)
                        if world.devices[device].group.keys().is_some()
                            && world.devices[other].group.keys().is_some() =>
                    {
                        world.unpair(device, other);
                    }
                    (_, Some(title)) => {
                        world.rename_book(device, &title, &new_title);
                        last_titles.remove(&title);
                        last_titles.insert(new_title);
                    }
                    _ => {}
                }
                if choose(2) == 0 {
                    world.synchronize();
                }
            }
            world.synchronize_all();
            let titles: Vec<_> = (0..4).map(|device| world.list_titles(device)).collect();
            for title in last_titles {
                assert!(
                    titles.iter().any(|titles| titles.contains(&title)),
                    "history {history} lost {title}"
                );
            }
            if !completes_pairings {
                continue;
            }
            for first in 0..4 {
                let paired_devices = world.list_paired_devices(first);
                for second in 0..4 {
                    let sees_second = paired_devices.contains(&DEVICE_NAMES[second].to_owned());
                    let sees_first = world
                        .list_paired_devices(second)
                        .contains(&DEVICE_NAMES[first].to_owned());
                    assert_eq!(sees_first, sees_second, "history {history}");
                    if sees_first {
                        assert_eq!(titles[first], titles[second], "history {history}");
                    }
                }
            }
        }
    }

    /// The devices that stay paired have the same books after random unpairings.
    #[test]
    fn random_unpairings_keep_the_other_devices_connected() {
        check_random_unpairings(1..=25, true);
    }

    /// An unpairing during a pairing loses no book.
    #[test]
    fn random_unpairings_during_a_pairing_lose_no_book() {
        check_random_unpairings(26..=50, false);
    }
}
