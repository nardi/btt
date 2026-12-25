//! The open spaces of a group.
//!
//! The records in the personal spaces determine which spaces are open.

use std::collections::{BTreeMap, BTreeSet};

use otw::{Content, CopyId, Environment, ObjectId, SpaceAccess, SpaceId, StoredHead, Version};

use super::{DeviceGroup, GroupChange, GroupError, KeyUpdate, MembershipUpdate};
use crate::{
    keys::{DeviceId, DeviceKeys, KeyChange, derive_current_secret, is_removed},
    record::{AppRecord, GroupRecord},
};

impl<R: AppRecord> DeviceGroup<R> {
    /// Returns the open personal space of this device.
    pub(super) fn find_personal_space(&self) -> Result<SpaceId, GroupError> {
        self.find_own_space()
            .ok_or_else(|| otw::ClientError::SpaceNotOpen.into())
    }

    /// Lists the records in a space that this app can read.
    pub(super) fn list_records_in(
        &self,
        space: SpaceId,
    ) -> impl Iterator<Item = (CopyId, &Version, GroupRecord<R>)> {
        self.client
            .list_copies(space)
            .filter_map(|(copy, version)| match &version.content {
                Content::Value(value) => Some((copy, version, GroupRecord::decode(value)?)),
                Content::Deletion => None,
            })
    }

    /// Returns the object of a record of the application, and whether the record has a linked
    /// space.
    pub(super) fn find_record(
        &self,
        space: SpaceId,
        copy: CopyId,
    ) -> Result<(ObjectId, bool), GroupError> {
        let version = self
            .client
            .list_copies(space)
            .find(|(listed, _)| *listed == copy)
            .map(|(_, version)| version);
        match version.map(|version| (version.object, &version.content)) {
            Some((object, Content::Value(value))) => match GroupRecord::<R>::decode(value) {
                Some(GroupRecord::App(record)) => Ok((object, record.linked_space().is_some())),
                _ => Err(otw::ClientError::CopyNotFound.into()),
            },
            _ => Err(otw::ClientError::CopyNotFound.into()),
        }
    }

    /// Reports whether a space contains records of the group, and is not a linked space.
    pub(super) fn contains_records(&self, space: SpaceId) -> bool {
        self.device_spaces.contains_key(&space)
            || self.pairing_spaces.contains(&space)
            || self.personal_spaces.values().any(|open| *open == space)
    }

    /// Creates an object with a record in an open space.
    pub(super) fn write_record_in(
        &mut self,
        space: SpaceId,
        record: &GroupRecord<R>,
        object: ObjectId,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        let value = super::encode(record)?;
        let copy = CopyId(environment.create_random_bytes());
        change.heads.push(
            self.client
                .create_object(space, object, copy, value, environment)?,
        );
        Ok(())
    }

    /// Updates the spaces or removes duplicates after a change of a record of the application.
    pub(super) fn finish_record_change(
        &mut self,
        has_linked_space: bool,
        object: ObjectId,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        if has_linked_space {
            self.update_spaces(environment, change)
        } else {
            self.remove_identical_records(Some(object), environment, change)
        }
    }

    /// Saves new keys in the group and in a change.
    pub(super) fn replace_keys(&mut self, keys: DeviceKeys, change: &mut GroupChange<R>) {
        self.keys = Some(keys.clone());
        change.keys = KeyUpdate::Replaced(keys);
    }

    /// Opens each space that has a record and closes the other spaces.
    ///
    /// If the keys of a space changed, its heads move to the space with the new keys. An edit that
    /// this device made before it received the new keys is therefore not lost.
    pub(super) fn open_recorded_spaces(
        &mut self,
        load_heads: &mut dyn FnMut(&SpaceAccess) -> Vec<StoredHead>,
        change: &mut GroupChange<R>,
    ) {
        let personal_spaces_before = std::mem::take(&mut self.personal_spaces);
        let linked_spaces_before = std::mem::take(&mut self.linked_spaces);
        self.pairing_spaces.clear();
        self.device_spaces.clear();
        if let Some(keys) = self.keys.clone() {
            let mut unread_secrets = vec![keys.personal_secret.clone()];
            while let Some(base) = unread_secrets.pop() {
                if self.personal_spaces.contains_key(&base.to_bytes()) {
                    continue;
                }
                let secret = derive_current_secret(&base, &keys.key_changes);
                let personal_space = self.open_space(SpaceAccess::Editor(secret), load_heads);
                let space_before = personal_spaces_before.get(&base.to_bytes());
                self.move_heads(space_before, personal_space, change);
                self.personal_spaces.insert(base.to_bytes(), personal_space);
                let records: Vec<_> = self
                    .list_records_in(personal_space)
                    .map(|(copy, _, record)| (copy, record))
                    .collect();
                for (copy, record) in records {
                    match record {
                        GroupRecord::PairedSpace(secret) => unread_secrets.push(secret),
                        GroupRecord::Device(device) => {
                            unread_secrets.push(device.personal_secret);
                        }
                        GroupRecord::App(record) => {
                            let Some(linked) = record.linked_space() else {
                                continue;
                            };
                            let access = self.derive_linked_access(&linked);
                            let space = self.open_space(access, load_heads);
                            let space_before = linked_spaces_before.get(&copy);
                            self.move_heads(space_before, space, change);
                            self.linked_spaces.insert(copy, space);
                        }
                        GroupRecord::KeyChanges(_) | GroupRecord::Unpaired => {}
                    }
                }
            }
            for secret in &keys.pairing_spaces {
                let space = self.open_space(SpaceAccess::Editor(secret.clone()), load_heads);
                self.pairing_spaces.insert(space);
            }
            self.open_device_spaces(&keys, load_heads);
        }
        let linked_spaces: BTreeSet<SpaceId> = self.linked_spaces.values().copied().collect();
        let closed_spaces: Vec<SpaceId> = self
            .client
            .list_spaces()
            .filter(|space| !self.contains_records(*space) && !linked_spaces.contains(space))
            .collect();
        for space in &closed_spaces {
            self.client.remove_space(*space);
        }
        change.closed_spaces.extend(closed_spaces);
    }

    /// Opens the space that this device has in common with each other device of the user.
    fn open_device_spaces(
        &mut self,
        keys: &DeviceKeys,
        load_heads: &mut dyn FnMut(&SpaceAccess) -> Vec<StoredHead>,
    ) {
        let own_key = keys.private_key.derive_public_key();
        for device in self.list_devices().into_values() {
            if device.public_key != own_key
                && let Some(secret) = keys.private_key.derive_common_secret(&device.public_key)
            {
                let space = self.open_space(SpaceAccess::Editor(secret), load_heads);
                self.device_spaces
                    .insert(space, DeviceId::from_public_key(&device.public_key));
            }
        }
    }

    fn open_space(
        &mut self,
        access: SpaceAccess,
        load_heads: &mut dyn FnMut(&SpaceAccess) -> Vec<StoredHead>,
    ) -> SpaceId {
        let space = access.derive_space_id();
        let heads = load_heads(&access);
        self.client.add_space(access, heads);
        space
    }

    fn move_heads(&mut self, from: Option<&SpaceId>, to: SpaceId, change: &mut GroupChange<R>) {
        if let Some(from) = from
            && *from != to
            // The user can edit both spaces, and a blob has the same length in each space. The
            // heads can therefore always be copied.
            && let Ok(heads) = self.client.copy_heads(*from, to, |_| true)
        {
            change.heads.extend(heads);
        }
    }

    /// Deletes the keys and closes all spaces.
    pub(super) fn leave_group(&mut self, change: &mut GroupChange<R>) {
        // Two personal spaces can contain the same record before one of them is removed.
        let mut released_records: Vec<(ObjectId, R)> = Vec::new();
        for copy in self.list_records() {
            let entry = (copy.object, copy.record);
            if !released_records.contains(&entry) {
                released_records.push(entry);
            }
        }
        change.membership = MembershipUpdate::Left {
            released_records,
            devices: self.list_devices(),
        };
        change.keys = KeyUpdate::Deleted;
        self.keys = None;
        self.open_recorded_spaces(&mut |_| Vec::new(), change);
    }

    /// Opens and closes spaces after a change of the records, and exchanges the key changes with
    /// the other devices.
    pub(super) fn update_spaces(
        &mut self,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        loop {
            self.open_recorded_spaces(&mut |_| Vec::new(), change);
            let Some(keys) = &self.keys else {
                return Ok(());
            };
            let Some(key_changes) = self.list_received_key_changes(keys) else {
                self.leave_group(change);
                return Ok(());
            };
            if key_changes == keys.key_changes {
                self.inform_devices(environment, change)?;
                return self.remove_identical_records(None, environment, change);
            }
            let keys = DeviceKeys {
                key_changes,
                ..keys.clone()
            };
            self.replace_keys(keys, change);
        }
    }

    /// Returns the key changes of this device and the key changes that it received, or `None` if
    /// the user unpaired this device.
    fn list_received_key_changes(&self, keys: &DeviceKeys) -> Option<BTreeSet<KeyChange>> {
        let mut key_changes = keys.key_changes.clone();
        // An unpaired device can still write in the space that it has in common with this device.
        let device_spaces = self
            .device_spaces
            .iter()
            .filter(|(_, device)| !self.is_unpaired(**device))
            .map(|(space, _)| space);
        for space in device_spaces.chain(self.personal_spaces.values()) {
            for (_, _, record) in self.list_records_in(*space) {
                match record {
                    GroupRecord::KeyChanges(received) => key_changes.extend(received),
                    GroupRecord::Unpaired => return None,
                    _ => {}
                }
            }
        }
        (!is_removed(&key_changes, keys.derive_device_id())).then_some(key_changes)
    }

    /// Tells each other device the key changes, or that the user unpaired it.
    fn inform_devices(
        &mut self,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        let Some(keys) = &self.keys else {
            return Ok(());
        };
        if keys.key_changes.is_empty() {
            return Ok(());
        }
        let key_changes = GroupRecord::KeyChanges(keys.key_changes.clone());
        for (space, device) in self.device_spaces.clone() {
            let message = if self.is_unpaired(device) {
                GroupRecord::Unpaired
            } else {
                key_changes.clone()
            };
            let records: Vec<_> = self
                .list_records_in(space)
                .map(|(copy, _, record)| (copy, record))
                .collect();
            if records.iter().any(|(_, record)| *record == message) {
                continue;
            }
            if let Some((copy, _)) = records.first() {
                change.heads.push(self.client.edit_copy(
                    space,
                    *copy,
                    Content::Value(super::encode(&message)?),
                    environment,
                )?);
            } else {
                let object = ObjectId(environment.create_random_bytes());
                self.write_record_in(space, &message, object, environment, change)?;
            }
        }
        Ok(())
    }

    /// Deletes a record of the application if the personal space of this device and another
    /// personal space contain it without a difference. It checks all objects, or one object.
    ///
    /// A device that the user unpairs keeps its records. If the user pairs it again, it writes
    /// them as new records, and it also receives the records of the other devices. All devices
    /// select the same record to delete, because the order of the personal spaces never changes.
    /// If another device edits a duplicate before the deletion arrives, the edited copy stays.
    pub(super) fn remove_identical_records(
        &mut self,
        selected: Option<ObjectId>,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        let Ok(own_space) = self.find_personal_space() else {
            return Ok(());
        };
        let mut objects: BTreeMap<ObjectId, Vec<(SpaceId, CopyId, R)>> = BTreeMap::new();
        for &space in self.personal_spaces.values() {
            for (copy, version) in self.client.list_copies(space) {
                if selected.is_none_or(|object| object == version.object)
                    && let Content::Value(value) = &version.content
                    && let Some(GroupRecord::App(record)) = GroupRecord::decode(value)
                {
                    objects
                        .entry(version.object)
                        .or_default()
                        .push((space, copy, record));
                }
            }
        }
        let mut duplicates = BTreeSet::new();
        for copies in objects.values() {
            for (_, _, own_record) in copies.iter().filter(|(space, ..)| *space == own_space) {
                let mut identical = copies.iter().filter(|(_, _, record)| record == own_record);
                if identical.clone().any(|(space, ..)| *space != own_space)
                    && let Some((space, copy, _)) = identical.next_back()
                {
                    duplicates.insert((*space, *copy));
                }
            }
        }
        for (space, copy) in duplicates {
            change.heads.push(self.client.edit_copy(
                space,
                copy,
                Content::Deletion,
                environment,
            )?);
        }
        Ok(())
    }
}
