//! Devices with a [`DeviceGroup`] each, which synchronize through one store in memory.

use std::collections::BTreeMap;

use otw::{
    ConnectionId, Content, CopyId, Environment, ObjectId, SlotId, SpaceAccess, SpaceId,
    SpaceSecret, StorageChange, StoredHead, TransportEvent, memory_store::MemoryStore,
};
use serde::{Deserialize, Serialize};

use crate::{
    DeviceGroup, DeviceId, DeviceKeys, GroupChange, GroupError, KeyUpdate, MembershipUpdate,
    PairingCode,
    record::{AppRecord, LinkedSpace},
};

/// The connection of each device to the store.
pub(crate) const CONNECTION: ConnectionId = ConnectionId(0);

/// The names of the devices, in the order of their numbers in a [`World`].
pub(crate) const DEVICE_NAMES: [&str; 6] = ["Laptop", "Phone", "Tablet", "Desktop", "Watch", "Car"];

/// The records of an application that manages books.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum TestRecord {
    /// A record without a linked space.
    Book(String),
    /// A linked space whose keys change after an unpairing.
    Shelf(SpaceSecret),
    /// A linked space with fixed keys.
    Loan(SpaceAccess),
}

impl AppRecord for TestRecord {
    type Profile = Owner;

    fn linked_space(&self) -> Option<LinkedSpace> {
        match self {
            TestRecord::Book(_) => None,
            TestRecord::Shelf(base) => Some(LinkedSpace::FollowingKeyChanges(base.clone())),
            TestRecord::Loan(access) => Some(LinkedSpace::FixedKeys(access.clone())),
        }
    }
}

/// The profile of a device.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Owner {
    pub(crate) owner: String,
}

/// What a device saved.
#[derive(Default)]
pub(crate) struct Storage {
    pub(crate) keys: Option<DeviceKeys>,
    pub(crate) heads: BTreeMap<(SpaceId, SlotId), StoredHead>,
    /// The records that the group released and that the device did not create again yet.
    pub(crate) released_records: Vec<(ObjectId, TestRecord)>,
}

impl Storage {
    fn save_head(&mut self, change: &StorageChange) {
        for slot in &change.replaced_slots {
            self.heads.remove(&(change.space, *slot));
        }
        let slot = change.head.version.slot;
        self.heads.insert((change.space, slot), change.head.clone());
    }

    fn list_heads(&self, space: SpaceId) -> Vec<StoredHead> {
        self.heads
            .iter()
            .filter(|((saved, _), _)| *saved == space)
            .map(|(_, head)| head.clone())
            .collect()
    }
}

/// A group, and what its application saved.
pub(crate) struct Device {
    pub(crate) group: DeviceGroup<TestRecord>,
    pub(crate) storage: Storage,
    pub(crate) is_online: bool,
}

impl Device {
    /// Saves a change in the same way as an application.
    fn save_change(&mut self, change: GroupChange<TestRecord>) {
        match &change.keys {
            KeyUpdate::Unchanged => {}
            KeyUpdate::Replaced(keys) => self.storage.keys = Some(keys.clone()),
            KeyUpdate::Deleted => self.storage.keys = None,
        }
        for head in &change.heads {
            self.storage.save_head(head);
        }
        for closed in &change.closed_spaces {
            assert!(
                self.group
                    .client()
                    .list_spaces()
                    .all(|open| open != *closed)
            );
            self.storage.heads.retain(|(space, _), _| space != closed);
        }
        self.group.confirm_storage(&change);
        if let MembershipUpdate::Left {
            released_records, ..
        } = change.membership
        {
            self.storage.released_records.extend(released_records);
        }
        assert_eq!(self.group.keys(), self.storage.keys.as_ref());
        for space in self.group.client().list_spaces() {
            assert_eq!(
                self.group.client().list_heads(space).count(),
                self.storage.list_heads(space).len(),
                "The device did not save all heads."
            );
        }
    }
}

/// Devices and the store that connects them.
pub(crate) struct World {
    pub(crate) store: MemoryStore,
    pub(crate) devices: Vec<Device>,
    pub(crate) now: u64,
    pub(crate) random_state: u64,
}

/// Calls an action with the time and the random source of a [`World`].
fn use_environment<T>(
    now: u64,
    random_state: &mut u64,
    action: impl FnOnce(&mut Environment) -> T,
) -> T {
    action(&mut Environment {
        now,
        fill_random_bytes: &mut |bytes| {
            for chunk in bytes.chunks_mut(8) {
                // The SplitMix64 generator.
                *random_state = random_state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut value = *random_state;
                value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                value ^= value >> 31;
                chunk.copy_from_slice(&value.to_be_bytes()[..chunk.len()]);
            }
        },
    })
}

impl World {
    pub(crate) fn new(device_count: usize) -> Self {
        let devices = (0..device_count)
            .map(|_| {
                let mut group = DeviceGroup::default();
                group.client_mut().add_connection(CONNECTION);
                Device {
                    group,
                    storage: Storage::default(),
                    is_online: true,
                }
            })
            .collect();
        Self {
            store: MemoryStore::default(),
            devices,
            now: 1_000,
            random_state: 1,
        }
    }

    fn create_environment<T>(&mut self, action: impl FnOnce(&mut Environment) -> T) -> T {
        self.now += 1;
        use_environment(self.now, &mut self.random_state, action)
    }

    /// Performs an action on the group of a device and saves the change.
    pub(crate) fn try_act(
        &mut self,
        device: usize,
        action: impl FnOnce(
            &mut DeviceGroup<TestRecord>,
            &mut Environment,
        ) -> Result<GroupChange<TestRecord>, GroupError>,
    ) -> Result<(), GroupError> {
        self.now += 1;
        let group = &mut self.devices[device].group;
        let change = use_environment(self.now, &mut self.random_state, |environment| {
            action(group, environment)
        })?;
        self.devices[device].save_change(change);
        Ok(())
    }

    pub(crate) fn act(
        &mut self,
        device: usize,
        action: impl FnOnce(
            &mut DeviceGroup<TestRecord>,
            &mut Environment,
        ) -> Result<GroupChange<TestRecord>, GroupError>,
    ) {
        self.try_act(device, action).unwrap();
    }

    /// Closes the application of a device and opens it again.
    pub(crate) fn restart(&mut self, device: usize) {
        let storage = &self.devices[device].storage;
        let mut group = DeviceGroup::restore(storage.keys.clone(), |access| {
            storage.list_heads(access.derive_space_id())
        });
        group.client_mut().add_connection(CONNECTION);
        self.devices[device].group = group;
    }

    fn receive(&mut self, device: usize, event: &TransportEvent) -> bool {
        self.now += 1;
        let group = &mut self.devices[device].group;
        let change = use_environment(self.now, &mut self.random_state, |environment| {
            group.receive_event(CONNECTION, event, environment)
        });
        let has_change = change.is_some();
        if let Some(change) = change {
            self.devices[device].save_change(change);
        }
        has_change
    }

    /// Exchanges blobs between the store and the online devices until nothing changes.
    pub(crate) fn synchronize(&mut self) {
        loop {
            let mut has_change = false;
            for device in 0..self.devices.len() {
                if !self.devices[device].is_online {
                    continue;
                }
                let spaces: Vec<SpaceId> =
                    self.devices[device].group.client().list_spaces().collect();
                for event in self.store.list_blobs(&spaces) {
                    has_change |= self.receive(device, &event);
                }
                let commands = self.devices[device].group.client_mut().list_commands();
                for (_, command) in commands {
                    has_change = true;
                    for event in self.store.perform_command(command) {
                        self.receive(device, &event);
                    }
                }
            }
            if !has_change {
                return;
            }
        }
    }

    pub(crate) fn synchronize_all(&mut self) {
        for device in &mut self.devices {
            device.is_online = true;
        }
        self.synchronize();
    }

    /// Changes whether a device can reach the store, and then synchronizes.
    pub(crate) fn set_online(&mut self, device: usize, is_online: bool) {
        self.devices[device].is_online = is_online;
        self.synchronize();
    }

    pub(crate) fn create_profile(device: usize) -> Owner {
        Owner {
            owner: DEVICE_NAMES[device].to_owned(),
        }
    }

    /// Creates the released records again, as an application does that has no other copy.
    fn create_released_records(&mut self, device: usize) {
        if self.devices[device].group.keys().is_none() {
            return;
        }
        for (object, record) in std::mem::take(&mut self.devices[device].storage.released_records) {
            let result = self.try_act(device, |group, environment| {
                group.create_record(object, record.clone(), environment)
            });
            if result.is_err() {
                self.create_record(device, record);
            }
        }
    }

    pub(crate) fn create_record(&mut self, device: usize, record: TestRecord) {
        self.act(device, |group, environment| {
            let object = ObjectId(environment.create_random_bytes());
            group.create_record(object, record, environment)
        });
    }

    pub(crate) fn show_pairing_code(&mut self, device: usize) -> PairingCode {
        self.act(device, DeviceGroup::create_keys);
        self.act(device, |group, environment| {
            let profile = Self::create_profile(device);
            group.rename_device(DEVICE_NAMES[device], profile, environment)
        });
        self.create_released_records(device);
        self.devices[device].group.create_pairing_code().unwrap()
    }

    pub(crate) fn try_pair(&mut self, device: usize, code: &PairingCode) -> Result<(), GroupError> {
        self.try_act(device, |group, environment| {
            let profile = Self::create_profile(device);
            group.pair(code, DEVICE_NAMES[device], profile, environment)
        })?;
        self.create_released_records(device);
        Ok(())
    }

    pub(crate) fn pair(&mut self, showing: usize, scanning: usize) {
        let code = self.show_pairing_code(showing);
        self.try_pair(scanning, &code).unwrap();
    }

    pub(crate) fn find_device_id(&self, device: usize) -> DeviceId {
        self.devices[device].group.find_own_device_id().unwrap()
    }

    /// Unpairs a device on another device.
    pub(crate) fn unpair(&mut self, acting: usize, removed: usize) {
        let removed = self.find_device_id(removed);
        self.act(acting, |group, environment| {
            group.unpair(removed, environment)
        });
    }

    /// Lists the names of the paired devices that a device knows.
    pub(crate) fn list_paired_devices(&self, device: usize) -> Vec<String> {
        let group = &self.devices[device].group;
        let own_device = group.find_own_device_id();
        let mut names: Vec<String> = group
            .list_devices()
            .into_iter()
            .filter(|(id, _)| Some(*id) != own_device && !group.is_unpaired(*id))
            .map(|(_, record)| record.name)
            .chain(std::iter::repeat_n(
                String::new(),
                group.count_unnamed_devices(),
            ))
            .collect();
        names.sort();
        names
    }

    fn find_book(&self, device: usize, title: &str) -> (SpaceId, CopyId) {
        let book = TestRecord::Book(title.to_owned());
        let copy = self.devices[device]
            .group
            .list_records()
            .find(|copy| copy.record == book)
            .unwrap();
        (copy.space, copy.copy)
    }

    pub(crate) fn add_book(&mut self, device: usize, title: &str) {
        self.create_record(device, TestRecord::Book(title.to_owned()));
    }

    pub(crate) fn rename_book(&mut self, device: usize, title: &str, new_title: &str) {
        let (space, copy) = self.find_book(device, title);
        let book = TestRecord::Book(new_title.to_owned());
        self.act(device, |group, environment| {
            group.edit_record(space, copy, book, environment)
        });
    }

    /// Lists the titles of the books that a device has, in its group or released from it.
    pub(crate) fn list_titles(&self, device: usize) -> Vec<String> {
        let device = &self.devices[device];
        let released_records = device.storage.released_records.iter();
        let mut titles: Vec<String> = device
            .group
            .list_records()
            .map(|copy| copy.record)
            .chain(released_records.map(|(_, record)| record.clone()))
            .filter_map(|record| match record {
                TestRecord::Book(title) => Some(title),
                TestRecord::Shelf(_) | TestRecord::Loan(_) => None,
            })
            .collect();
        titles.sort();
        titles
    }

    /// Returns the values of the objects in a space that a device opened.
    pub(crate) fn list_values(&self, device: usize, space: SpaceId) -> Vec<Vec<u8>> {
        self.devices[device]
            .group
            .client()
            .list_copies(space)
            .filter_map(|(_, version)| match &version.content {
                Content::Value(value) => Some(value.clone()),
                Content::Deletion => None,
            })
            .collect()
    }

    /// Returns the copy ID of a record on a device. Each device assigns its own copy IDs.
    pub(crate) fn find_copy(&self, device: usize, record: &TestRecord) -> CopyId {
        let group = &self.devices[device].group;
        group
            .list_records()
            .find(|copy| copy.record == *record)
            .unwrap()
            .copy
    }

    /// Writes a value in a linked space, and then the record that gives access to the space.
    pub(crate) fn create_linked_record(&mut self, device: usize, record: TestRecord, value: &[u8]) {
        let linked = record.linked_space().unwrap();
        self.now += 1;
        let current = &mut self.devices[device];
        let access = current.group.derive_linked_access(&linked);
        let space = access.derive_space_id();
        current.group.client_mut().add_space(access, Vec::new());
        let change = use_environment(self.now, &mut self.random_state, |environment| {
            let object = ObjectId(environment.create_random_bytes());
            let copy = CopyId(environment.create_random_bytes());
            current.group.client_mut().create_object(
                space,
                object,
                copy,
                value.to_vec(),
                environment,
            )
        })
        .unwrap();
        current.storage.save_head(&change);
        current.group.client_mut().confirm_storage(&change);
        self.create_record(device, record);
    }

    /// Returns a secret for a linked space.
    pub(crate) fn create_secret(&mut self) -> SpaceSecret {
        self.create_environment(|environment| {
            SpaceSecret::from_bytes(environment.create_random_bytes())
        })
    }
}

#[cfg(test)]
mod tests {
    //! Two devices pair and synchronize a book.

    use otw::ConnectionId;

    use crate::group_testing::{
        CONNECTION, DEVICE_NAMES, Device, Owner, Storage, TestRecord, World,
    };

    /// The devices save each change, so that they have the same state after a restart.
    #[test]
    fn paired_devices_save_what_they_synchronize() {
        let mut world = World::new(2);
        world.pair(0, 1);
        world.add_book(0, "Emma");
        world.synchronize();
        world.restart(1);
        let device: &Device = &world.devices[1];
        let storage: &Storage = &device.storage;
        assert_eq!(storage.released_records, Vec::new());
        assert_eq!(CONNECTION, ConnectionId(0));
        let devices = device.group.list_devices();
        let owners: Vec<&Owner> = devices.values().map(|record| &record.profile).collect();
        assert_eq!(owners.len(), 2);
        assert!(owners.contains(&&World::create_profile(0)));
        assert_eq!(World::create_profile(1).owner, DEVICE_NAMES[1]);
        let records: Vec<_> = device
            .group
            .list_records()
            .map(|copy| copy.record)
            .collect();
        assert_eq!(records, [TestRecord::Book("Emma".into())]);
    }
}
