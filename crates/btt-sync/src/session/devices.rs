//! The devices of the user: their names, pairing, unpairing and the authors of trips.
//!
//! The [`DeviceGroup`](otw_devices::DeviceGroup) of the session stores the devices and exchanges
//! their keys.

use std::collections::{BTreeMap, BTreeSet};

use otw::Environment;
use otw_devices::{DeviceId, DeviceRecord, PairingCode};

use super::{DeviceContent, Session, SessionChange, SyncError, TripAuthor, create_user_id};
use crate::{
    identity::{UserId, UserName},
    invitation::Invitation,
    record::{Author, TripRecord, UserProfile},
};

/// The devices and the IDs of the user, to recognize them as authors.
pub(super) struct AuthorDirectory {
    own_device: Option<DeviceId>,
    devices: BTreeMap<DeviceId, DeviceRecord<UserProfile>>,
    user_ids: BTreeSet<UserId>,
}

impl AuthorDirectory {
    /// Reports whether the author is the user of this device.
    pub(super) fn is_user(&self, author: &Author) -> bool {
        Some(author.device) == self.own_device
            || self.devices.contains_key(&author.device)
            || self.user_ids.contains(&author.user)
    }

    /// Describes the creator and the last editor of a trip.
    pub(super) fn describe_authors(&self, trip: &TripRecord) -> (TripAuthor, TripAuthor) {
        let (creator, editor) = (&trip.creator, &trip.editor);
        let needs_code = !creator.name.is_empty()
            && creator.name == editor.name
            && creator.user != editor.user
            && !self.is_user(creator)
            && !self.is_user(editor);
        let describe = |author: &Author| {
            if Some(author.device) == self.own_device {
                TripAuthor::ThisDevice
            } else if self.is_user(author) {
                let device = self.devices.get(&author.device);
                TripAuthor::PairedDevice {
                    name: device.map(|it| it.name.clone()).unwrap_or_default(),
                }
            } else if needs_code {
                TripAuthor::OtherPerson {
                    name: format!("{} ({})", author.name, author.user.create_short_code()),
                }
            } else {
                TripAuthor::OtherPerson {
                    name: author.name.clone(),
                }
            }
        };
        (describe(creator), describe(editor))
    }
}

impl Session {
    pub(super) fn create_author_directory(&self) -> AuthorDirectory {
        AuthorDirectory {
            own_device: self.group.find_own_device_id(),
            devices: self.group.list_devices(),
            user_ids: self.list_user_ids(),
        }
    }

    /// Returns the current name of the user. Each device can change it, and the last change
    /// applies.
    pub(super) fn find_user_name(&self) -> UserName {
        self.group
            .list_devices()
            .into_values()
            .map(|device| device.profile.user_name)
            .chain([self.settings.user_name.clone()])
            .max()
            .unwrap_or_default()
    }

    /// Lists the IDs that the devices created for the user.
    pub(super) fn list_user_ids(&self) -> BTreeSet<UserId> {
        self.group
            .list_devices()
            .into_values()
            .map(|device| device.profile.user)
            .chain(self.settings.user)
            .filter(|user| *user != UserId::default())
            .collect()
    }

    /// Returns the user of this device as an author. Paired devices use the same user ID.
    pub(super) fn describe_author(&self) -> Author {
        Author {
            name: self.find_user_name().text,
            user: self.list_user_ids().first().copied().unwrap_or_default(),
            device: self.group.find_own_device_id().unwrap_or_default(),
        }
    }

    /// Changes the name of the user on all devices of the user. Other people see it after the next
    /// edit of a trip.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the name cannot be encrypted.
    pub fn set_editor_name(
        &mut self,
        name: String,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        let current = self.find_user_name();
        if current.text == name {
            return Ok(change);
        }
        self.settings.user_name = UserName {
            chosen_at: environment.now.max(current.chosen_at + 1),
            text: name,
        };
        change.settings = Some(self.settings.clone());
        let own_device = self.group.find_own_device_id();
        if let Some(device) = own_device.and_then(|id| self.group.list_devices().remove(&id)) {
            self.write_device_record(&device.name, environment, &mut change)?;
        }
        Ok(change)
    }

    /// Saves the names of this device and its user in the personal space of the device.
    pub(super) fn write_device_record(
        &mut self,
        name: &str,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), SyncError> {
        let profile = UserProfile {
            user: self.settings.user.unwrap_or_default(),
            user_name: self.find_user_name(),
        };
        let group_change = self.group.rename_device(name, profile, environment)?;
        self.record_group_change(group_change, change);
        Ok(())
    }

    fn create_pairing_invitation(&self) -> Option<Invitation> {
        self.group.create_pairing_code().map(Invitation::Pairing)
    }

    /// Creates the pairing invitation before the user selects synchronization.
    ///
    /// The device that opens it finds no trips until this device calls
    /// [`Session::synchronize_everything`].
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the keys cannot be encrypted.
    pub fn prepare_pairing(
        &mut self,
        environment: &mut Environment,
    ) -> Result<(Option<Invitation>, SessionChange), SyncError> {
        let mut change = SessionChange::default();
        self.start_synchronization(environment, &mut change)?;
        Ok((self.create_pairing_invitation(), change))
    }

    /// Returns the invitation that pairs another device with this one, or `None` before
    /// [`Session::synchronize_everything`].
    pub fn find_pairing_invitation(&self) -> Option<Invitation> {
        if self.synchronizes_everything() {
            self.create_pairing_invitation()
        } else {
            None
        }
    }

    /// Pairs this device with the device that created the pairing code.
    ///
    /// If each of the devices has other paired devices, all of them become one group. If the user
    /// unpaired this device from that group, this device first gets new keys and a new user ID.
    ///
    /// # Errors
    ///
    /// Returns [`SyncError::OwnPairingCode`] for the code of this device, and
    /// [`SyncError::UnpairedDevice`] for the code of a device that the user unpaired from this
    /// one.
    pub fn pair_device(
        &mut self,
        code: &PairingCode,
        content: &DeviceContent,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        // A device that the group of the code removed leaves its group, so it needs a new user ID.
        let leaves_group = self.group.find_own_device_id().is_some_and(|device| {
            code.key_changes
                .iter()
                .any(|key_change| key_change.removed_device == device)
        });
        let user = self
            .settings
            .user
            .filter(|_| !leaves_group)
            .unwrap_or_else(|| create_user_id(environment));
        let profile = UserProfile {
            user,
            user_name: self.find_user_name(),
        };
        let group_change = self.group.pair(code, content.name, profile, environment)?;
        let mut change = SessionChange::default();
        self.record_group_change(group_change, &mut change);
        self.save_user(user, &mut change);
        self.connect_content(content, environment, &mut change)?;
        Ok(change)
    }

    /// Unpairs a device and replaces the keys of all private data.
    ///
    /// The other devices receive the new keys when they are online. The unpaired device keeps a
    /// copy of its trips and travellers. It also keeps its access to shared trips if its app is
    /// modified, because other people have the same keys.
    ///
    /// # Errors
    ///
    /// Returns a [`SyncError`] if the private data cannot be encrypted.
    pub fn unpair_device(
        &mut self,
        device: DeviceId,
        environment: &mut Environment,
    ) -> Result<SessionChange, SyncError> {
        let mut change = SessionChange::default();
        let group_change = self.group.unpair(device, environment)?;
        self.record_group_change(group_change, &mut change);
        self.update_content(environment, &mut change)?;
        Ok(change)
    }
}
