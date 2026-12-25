//! The devices of a group: their descriptions, pairing and unpairing.

use std::collections::BTreeMap;

use otw::{Content, Environment, ObjectId};

use super::{DeviceGroup, GroupChange, GroupError};
use crate::{
    keys::{DeviceId, DeviceKeys, KeyChange, derive_current_secret, is_removed},
    pairing_code::PairingCode,
    record::{AppRecord, DeviceRecord, GroupRecord},
};

impl<R: AppRecord> DeviceGroup<R> {
    /// Returns the ID of this device, or `None` if it has no keys.
    pub fn find_own_device_id(&self) -> Option<DeviceId> {
        self.keys().map(DeviceKeys::derive_device_id)
    }

    /// Lists the devices of the group that this device knows. The list contains unpaired devices.
    pub fn list_devices(&self) -> BTreeMap<DeviceId, DeviceRecord<R::Profile>> {
        let mut devices: BTreeMap<DeviceId, DeviceRecord<R::Profile>> = BTreeMap::new();
        for space in self.personal_spaces.values().chain(&self.pairing_spaces) {
            for (_, _, record) in self.list_records_in(*space) {
                let GroupRecord::Device(device) = record else {
                    continue;
                };
                let id = DeviceId::from_public_key(&device.public_key);
                if devices
                    .get(&id)
                    .is_none_or(|listed| listed.saved_at < device.saved_at)
                {
                    devices.insert(id, device);
                }
            }
        }
        devices
    }

    /// Reports whether the user unpaired a device.
    pub fn is_unpaired(&self, device: DeviceId) -> bool {
        self.keys()
            .is_some_and(|keys| is_removed(&keys.key_changes, device))
    }

    /// Counts the other devices whose description did not arrive yet. A device that read a pairing
    /// code knows the personal space of the other device before the name of that device.
    pub fn count_unnamed_devices(&self) -> usize {
        let own_secret = self.keys().map(|keys| keys.personal_secret.to_bytes());
        let devices = self.list_devices();
        self.personal_spaces
            .keys()
            .filter(|secret| {
                Some(**secret) != own_secret
                    && !devices
                        .values()
                        .any(|device| device.personal_secret.to_bytes() == **secret)
            })
            .count()
    }

    /// Creates the keys of a device that is not paired. It does nothing if the device has keys.
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if a record cannot be saved.
    pub fn create_keys(
        &mut self,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        self.create_missing_keys(environment, &mut change)?;
        Ok(change)
    }

    fn create_missing_keys(
        &mut self,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        if self.keys().is_none() {
            let keys = DeviceKeys::create(environment);
            self.replace_keys(keys, change);
            self.update_spaces(environment, change)?;
        }
        Ok(())
    }

    /// Returns the code that pairs another device with this one, or `None` if the device has no
    /// keys.
    pub fn create_pairing_code(&self) -> Option<PairingCode> {
        self.keys().map(|keys| PairingCode {
            personal_secret: keys.personal_secret.clone(),
            key_changes: keys.key_changes.clone(),
        })
    }

    /// Pairs this device with the device that created the pairing code.
    ///
    /// If each of the devices has other paired devices, all of them become one group. If the group
    /// of the code unpaired this device, this device first leaves its group and gets new keys.
    ///
    /// # Errors
    ///
    /// Returns [`GroupError::OwnPairingCode`] for the code of this device, and
    /// [`GroupError::UnpairedDevice`] for the code of a device that the user unpaired from this
    /// one. It returns another [`GroupError`] if a record cannot be saved. The group does not
    /// change if the code is refused.
    pub fn pair(
        &mut self,
        code: &PairingCode,
        name: &str,
        profile: R::Profile,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let is_removed_by_code = self.check_pairing_code(code)?;
        let mut change = GroupChange::default();
        if is_removed_by_code {
            self.leave_group(&mut change);
        }
        self.create_missing_keys(environment, &mut change)?;
        self.write_device_record(name, profile.clone(), environment, &mut change)?;
        self.join_group(code, name, profile, environment, &mut change)?;
        Ok(change)
    }

    /// Connects this device and its group with the group of a pairing code.
    fn join_group(
        &mut self,
        code: &PairingCode,
        name: &str,
        profile: R::Profile,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        let Some(mut keys) = self.keys().cloned() else {
            return Err(otw::ClientError::SpaceNotOpen.into());
        };
        let is_paired = self
            .personal_spaces
            .contains_key(&code.personal_secret.to_bytes());
        if is_paired && code.key_changes.is_subset(&keys.key_changes) {
            return Ok(());
        }
        keys.key_changes.extend(&code.key_changes);
        let record = GroupRecord::PairedSpace(code.personal_secret.clone());
        let own_space = self.find_personal_space()?;
        let object = ObjectId(environment.create_random_bytes());
        self.write_record_in(own_space, &record, object, environment, change)?;

        // The other group does not know the key changes of this group yet. It receives them in the
        // space that has the keys in the code.
        let code_secret = derive_current_secret(&code.personal_secret, &code.key_changes);
        let common_secret = derive_current_secret(&code.personal_secret, &keys.key_changes);
        let has_more_changes = keys.key_changes != code.key_changes;
        if has_more_changes {
            keys.pairing_spaces.push(code_secret.clone());
        }
        let key_changes = keys.key_changes.clone();
        self.replace_keys(keys, change);
        self.update_spaces(environment, change)?;

        // The other devices find this device through its record in their space. This is the space
        // with the common keys, because a device closes the space with its old keys and can then
        // no longer receive a record there.
        let mut records = Vec::new();
        if let Some(device) = self.describe_device(name, profile, environment) {
            records.push((common_secret, GroupRecord::Device(device)));
        }
        if has_more_changes {
            records.push((code_secret, GroupRecord::KeyChanges(key_changes)));
        }
        for (secret, record) in records {
            let object = ObjectId(environment.create_random_bytes());
            let space = secret.derive_space_id();
            self.write_record_in(space, &record, object, environment, change)?;
        }
        Ok(())
    }

    /// Unpairs a device and replaces the keys of all private data.
    ///
    /// The other devices receive the new keys when they are online. It does nothing for this
    /// device, for an unknown device and for a device that is already unpaired.
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if the private data cannot be encrypted.
    pub fn unpair(
        &mut self,
        device: DeviceId,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        let Some(mut keys) = self.keys().cloned() else {
            return Ok(change);
        };
        let is_other_device =
            device != keys.derive_device_id() && self.list_devices().contains_key(&device);
        if !is_other_device || self.is_unpaired(device) {
            return Ok(change);
        }
        keys.key_changes
            .insert(KeyChange::create(device, environment));
        self.replace_keys(keys, &mut change);
        self.update_spaces(environment, &mut change)?;
        Ok(change)
    }

    /// Checks that this device can pair with a code, and reports whether the group of the code
    /// unpaired this device.
    fn check_pairing_code(&self, code: &PairingCode) -> Result<bool, GroupError> {
        if self
            .keys()
            .is_some_and(|keys| keys.personal_secret == code.personal_secret)
        {
            return Err(GroupError::OwnPairingCode);
        }
        if self.list_devices().iter().any(|(id, device)| {
            device.personal_secret == code.personal_secret && self.is_unpaired(*id)
        }) {
            return Err(GroupError::UnpairedDevice);
        }
        Ok(self
            .find_own_device_id()
            .is_some_and(|device| is_removed(&code.key_changes, device)))
    }

    /// Returns the record of this device with a new name and profile.
    fn describe_device(
        &self,
        name: &str,
        profile: R::Profile,
        environment: &Environment,
    ) -> Option<DeviceRecord<R::Profile>> {
        let keys = self.keys()?;
        let saved_before = self.list_devices().remove(&keys.derive_device_id());
        Some(DeviceRecord {
            name: name.to_owned(),
            public_key: keys.private_key.derive_public_key(),
            personal_secret: keys.personal_secret.clone(),
            profile,
            saved_at: saved_before.map_or(environment.now, |device| {
                environment.now.max(device.saved_at + 1)
            }),
        })
    }

    /// Saves the name and the profile of this device in its personal space.
    ///
    /// # Errors
    ///
    /// Returns a [`GroupError`] if the device has no keys or the record cannot be saved.
    pub fn rename_device(
        &mut self,
        name: &str,
        profile: R::Profile,
        environment: &mut Environment,
    ) -> Result<GroupChange<R>, GroupError> {
        let mut change = GroupChange::default();
        self.write_device_record(name, profile, environment, &mut change)?;
        Ok(change)
    }

    fn write_device_record(
        &mut self,
        name: &str,
        profile: R::Profile,
        environment: &mut Environment,
        change: &mut GroupChange<R>,
    ) -> Result<(), GroupError> {
        let space = self.find_personal_space()?;
        let device = self
            .describe_device(name, profile, environment)
            .ok_or(otw::ClientError::SpaceNotOpen)?;
        let saved_before = self
            .list_records_in(space)
            .find_map(|(copy, _, record)| match record {
                GroupRecord::Device(saved) if saved.public_key == device.public_key => {
                    Some((copy, saved))
                }
                _ => None,
            });
        match saved_before {
            Some((_, saved)) if saved.name == device.name && saved.profile == device.profile => {}
            Some((copy, _)) => {
                let value = super::encode::<R>(&GroupRecord::Device(device))?;
                change.heads.push(self.client.edit_copy(
                    space,
                    copy,
                    Content::Value(value),
                    environment,
                )?);
            }
            None => {
                let object = ObjectId(environment.create_random_bytes());
                let record = GroupRecord::Device(device);
                self.write_record_in(space, &record, object, environment, change)?;
            }
        }
        Ok(())
    }
}
