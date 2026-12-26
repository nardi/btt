//! Tests with several devices and a relay in memory.

use std::{
    collections::{BTreeSet, HashMap},
    ops::RangeInclusive,
    time::Duration,
};

use btt_model::CURRENT_TRIP_SCHEMA_VERSION;
use chrono::NaiveDate;
use serde_json::{Value, json};

use super::*;
use crate::{
    invitation::PairingCode,
    record::{Author, TripRecord},
};

const RELAY: ConnectionId = ConnectionId(0);

/// The name of the person at each device.
const PERSON_NAMES: [&str; 6] = ["Alice", "Bob", "Carol", "Dave", "Erin", "Frank"];

/// The name of each device.
const DEVICE_NAMES: [&str; 6] = ["Laptop", "Phone", "Tablet", "Desktop", "Watch", "Server"];

/// A relay that stores the last event for each public key and `d` tag.
#[derive(Default)]
struct Relay {
    events: HashMap<(String, String), Value>,
}

/// The answers of the relay to one message.
#[derive(Default)]
struct RelayReply {
    /// The messages for the sender.
    answers: Vec<String>,
    /// An event that the relay sends to all devices.
    broadcast: Option<Value>,
}

impl Relay {
    fn receive_message(&mut self, message: &str) -> RelayReply {
        let message: Value = serde_json::from_str(message).unwrap();
        match message[0].as_str().unwrap() {
            "REQ" => {
                let until = message[2]["until"].as_u64().unwrap_or(u64::MAX);
                let authors = message[2]["authors"].as_array().unwrap();
                let answers = self
                    .events
                    .values()
                    .filter(|event| authors.contains(&event["pubkey"]))
                    .filter(|event| event["created_at"].as_u64().unwrap() <= until)
                    .map(|event| json!(["EVENT", message[1], event]).to_string())
                    .chain([json!(["EOSE", message[1]]).to_string()])
                    .collect();
                RelayReply {
                    answers,
                    broadcast: None,
                }
            }
            "EVENT" => {
                let event = &message[1];
                let tag = event["tags"][0][1].as_str().unwrap().to_owned();
                if event["kind"] == 5 {
                    self.events.retain(|_, stored| stored["id"] != tag);
                } else {
                    let public_key = event["pubkey"].as_str().unwrap().to_owned();
                    self.events.insert((public_key, tag), event.clone());
                }
                RelayReply {
                    answers: vec![json!(["OK", event["id"], true, ""]).to_string()],
                    broadcast: (event["kind"] != 5).then(|| event.clone()),
                }
            }
            _ => RelayReply::default(),
        }
    }
}

/// The saved data of a device.
#[derive(Clone, Default)]
struct Storage {
    settings: SynchronizationSettings,
    heads: BTreeMap<(SpaceId, SlotId), SavedHead>,
    trips: BTreeMap<TripId, SavedTrip>,
    travellers: BTreeMap<TravellerId, Traveller>,
}

impl Storage {
    /// Calls an action with everything that is saved on the device.
    fn use_content<T>(&self, name: &str, action: impl FnOnce(&DeviceContent) -> T) -> T {
        action(&DeviceContent {
            name,
            trips: &self.trips.values().cloned().collect::<Vec<_>>(),
            travellers: &self.travellers.values().cloned().collect::<Vec<_>>(),
        })
    }

    fn save_change(&mut self, change: &SessionChange) {
        if let Some(settings) = &change.settings {
            self.settings = settings.clone();
        }
        for storage in &change.heads {
            for slot in &storage.replaced_slots {
                self.heads.remove(&(storage.space, *slot));
            }
            let slot = storage.head.version.slot;
            self.heads.insert(
                (storage.space, slot),
                SavedHead {
                    space: storage.space,
                    slot,
                    copy: storage.head.copy,
                    blob: storage.head.blob.clone(),
                },
            );
        }
        self.heads
            .retain(|(space, _), _| !change.closed_spaces.contains(space));
        for saved in &change.saved_trips {
            self.trips.insert(saved.trip.id, saved.clone());
        }
        for trip_id in &change.removed_trips {
            self.trips.remove(trip_id);
        }
        for traveller in &change.saved_travellers {
            self.travellers.insert(traveller.id, traveller.clone());
        }
        for traveller_id in &change.removed_travellers {
            self.travellers.remove(traveller_id);
        }
    }
}

struct Device {
    session: Session,
    storage: Storage,
    is_online: bool,
    /// The messages from the relay that the device has not received yet.
    inbox: Vec<String>,
    /// The number of trips that are too large to be connected to other devices.
    local_trip_count: usize,
}

/// Devices with one relay, a clock and a random source that repeats for each test.
struct World {
    relay: Relay,
    devices: Vec<Device>,
    now: u64,
    random_state: u64,
    /// The time for the upload delays.
    clock: Duration,
}

impl World {
    fn new(device_count: usize) -> Self {
        let mut world = Self {
            relay: Relay::default(),
            devices: Vec::new(),
            now: 1_000,
            random_state: 1,
            clock: Duration::ZERO,
        };
        for (index, name) in PERSON_NAMES.iter().take(device_count).enumerate() {
            world.devices.push(Device {
                session: Session::default(),
                storage: Storage::default(),
                is_online: true,
                inbox: Vec::new(),
                local_trip_count: 0,
            });
            world.act(index, |session, _, environment| {
                session.set_editor_name((*name).to_owned(), environment)
            });
        }
        world
    }

    /// Performs an action on a device and saves the result.
    fn try_act(
        &mut self,
        device: usize,
        action: impl FnOnce(
            &mut Session,
            &Storage,
            &mut Environment,
        ) -> Result<SessionChange, SyncError>,
    ) -> Result<(), SyncError> {
        self.now += 1;
        let random_state = &mut self.random_state;
        // This is the SplitMix64 generator.
        let mut fill_random_bytes = |bytes: &mut [u8]| {
            for chunk in bytes.chunks_mut(8) {
                *random_state = random_state.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let mut mixed = *random_state;
                mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                chunk.copy_from_slice(&(mixed ^ (mixed >> 31)).to_be_bytes()[..chunk.len()]);
            }
        };
        let mut environment = Environment {
            now: self.now,
            fill_random_bytes: &mut fill_random_bytes,
        };
        let Device {
            session, storage, ..
        } = &mut self.devices[device];
        let change = action(session, storage, &mut environment)?;
        storage.save_change(&change);
        session.confirm_storage(&change);
        self.check_storage(device);
        Ok(())
    }

    fn act(
        &mut self,
        device: usize,
        action: impl FnOnce(
            &mut Session,
            &Storage,
            &mut Environment,
        ) -> Result<SessionChange, SyncError>,
    ) {
        self.try_act(device, action).unwrap();
    }

    /// Checks that the saved trips are the same as the trips in the open spaces.
    fn check_storage(&self, device: usize) {
        let Device {
            session,
            storage,
            local_trip_count,
            ..
        } = &self.devices[device];
        let restored = session.list_restored_objects();
        for saved in &restored.saved_trips {
            assert_eq!(storage.trips.get(&saved.trip.id), Some(saved));
        }
        if session.synchronizes_everything() {
            assert_eq!(
                storage.trips.len(),
                restored.saved_trips.len() + local_trip_count
            );
            assert_eq!(storage.travellers.len(), restored.saved_travellers.len());
            for traveller in &restored.saved_travellers {
                assert_eq!(storage.travellers.get(&traveller.id), Some(traveller));
            }
        }
        let open_spaces: BTreeSet<_> = session.group.client().list_spaces().collect();
        assert!(
            storage
                .heads
                .keys()
                .all(|(space, _)| open_spaces.contains(space))
        );
    }

    fn restart(&mut self, device: usize) {
        let device = &mut self.devices[device];
        device.inbox.clear();
        device.session = Session::restore(
            device.storage.settings.clone(),
            device.storage.heads.values().cloned().collect(),
        );
        let change = device.session.list_restored_objects();
        device.storage.save_change(&change);
    }

    /// Connects all devices with the relay and synchronizes them.
    fn synchronize_all(&mut self) {
        for device in &mut self.devices {
            device.is_online = true;
        }
        self.synchronize();
    }

    /// Exchanges messages until no device has a message left.
    fn synchronize(&mut self) {
        for index in 0..self.devices.len() {
            let device = &mut self.devices[index];
            if !device.is_online {
                device.session.close_relay(RELAY);
                device.inbox.clear();
            } else if device.session.needs_relays()
                && device.session.relays.list_relays().next().is_none()
            {
                device.session.open_relay(RELAY);
            }
        }
        loop {
            let mut is_quiet = true;
            for index in 0..self.devices.len() {
                if !self.devices[index].is_online {
                    continue;
                }
                let mut messages: Vec<String> = Vec::new();
                for text in std::mem::take(&mut self.devices[index].inbox) {
                    is_quiet = false;
                    let clock = self.clock;
                    self.act(index, |session, _, environment| {
                        let answer = session.receive_message(RELAY, &text, clock, environment);
                        assert!(!answer.is_closed);
                        messages.extend(answer.messages);
                        Ok(answer.change)
                    });
                }
                messages.extend(self.take_all_messages(index));
                for message in messages {
                    is_quiet = false;
                    let reply = self.relay.receive_message(&message);
                    self.devices[index].inbox.extend(reply.answers);
                    if let Some(event) = reply.broadcast {
                        for device in self.devices.iter_mut().filter(|device| device.is_online) {
                            let message = json!(["EVENT", "live", event]).to_string();
                            device.inbox.push(message);
                        }
                    }
                }
            }
            if is_quiet {
                return;
            }
        }
    }

    /// Returns all messages of a device, and advances the clock over the delays of the uploads.
    fn take_all_messages(&mut self, device: usize) -> Vec<String> {
        let session = &mut self.devices[device].session;
        let mut messages = session.take_messages(self.clock);
        while let Some(time) = session.next_send_time() {
            self.clock = self.clock.max(time);
            messages.extend(session.take_messages(self.clock));
        }
        messages.into_iter().map(|(_, message)| message).collect()
    }

    fn create_trip(&mut self, device: usize, name: &str) -> TripId {
        let trip = Trip::new(name.into(), NaiveDate::from_ymd_opt(2026, 7, 1).unwrap());
        let trip_id = trip.id;
        self.act(device, |session, _, environment| {
            session.save_trip(trip, environment)
        });
        trip_id
    }

    /// Renames the trip with the name `from`.
    fn try_rename_trip(&mut self, device: usize, from: &str, to: &str) -> Result<(), SyncError> {
        let mut trip = self.find_trip(device, from).trip;
        trip.name = to.into();
        self.try_act(device, |session, _, environment| {
            session.save_trip(trip, environment)
        })
    }

    fn rename_trip(&mut self, device: usize, from: &str, to: &str) {
        self.try_rename_trip(device, from, to).unwrap();
    }

    fn find_trip(&self, device: usize, name: &str) -> SavedTrip {
        self.devices[device]
            .storage
            .trips
            .values()
            .find(|saved| saved.trip.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("Device {device} has no trip {name}."))
    }

    fn share_trip(&mut self, device: usize, name: &str, right: ShareRight) -> SpaceAccess {
        let saved = self.find_trip(device, name);
        let mut invitation = None;
        self.act(device, |session, _, environment| {
            let (created, change) = session.share_trip(&saved, right, environment)?;
            invitation = Some(created);
            Ok(change)
        });
        let link = invitation.unwrap().to_link();
        match Invitation::from_text(&link).unwrap() {
            Invitation::Trip(access) => access,
            Invitation::Pairing(_) => panic!("The invitation is for a trip."),
        }
    }

    fn open_shared_trip(&mut self, device: usize, access: SpaceAccess) {
        self.act(device, |session, _, environment| {
            session.open_shared_trip(access, environment)
        });
    }

    /// Pairs a device with the device that shows the code.
    fn pair(&mut self, showing: usize, scanning: usize) {
        let code = self.show_pairing_code(showing);
        self.try_scan_pairing_code(scanning, &code).unwrap();
    }

    fn show_pairing_code(&mut self, showing: usize) -> PairingCode {
        self.act(showing, |session, storage, environment| {
            storage.use_content(DEVICE_NAMES[showing], |content| {
                session.synchronize_everything(content, environment)
            })
        });
        let invitation = self.devices[showing].session.find_pairing_invitation();
        let link = invitation.unwrap().to_link();
        match Invitation::from_text(&link).unwrap() {
            Invitation::Pairing(code) => code,
            Invitation::Trip(_) => panic!("The invitation is for a device."),
        }
    }

    fn try_scan_pairing_code(
        &mut self,
        device: usize,
        code: &PairingCode,
    ) -> Result<(), SyncError> {
        self.try_act(device, |session, storage, environment| {
            storage.use_content(DEVICE_NAMES[device], |content| {
                session.pair_device(code, content, environment)
            })
        })
    }

    fn find_device_id(&self, device: usize) -> DeviceId {
        self.devices[device]
            .session
            .group
            .find_own_device_id()
            .unwrap()
    }

    /// Unpairs a device on another device.
    fn unpair(&mut self, acting: usize, removed: usize) {
        let removed = self.find_device_id(removed);
        self.act(acting, |session, _, environment| {
            session.unpair_device(removed, environment)
        });
    }

    /// Lists the paired devices that a device shows.
    fn list_paired_devices(&self, device: usize) -> Vec<String> {
        let status = self.devices[device].session.describe_status();
        let mut names: Vec<_> = status
            .paired_devices
            .into_iter()
            .map(|it| it.name)
            .collect();
        names.sort();
        names
    }

    /// Synchronizes after a change of the connected devices.
    fn set_online(&mut self, device: usize, is_online: bool) {
        self.devices[device].is_online = is_online;
        self.synchronize();
    }

    fn remove_trip(&mut self, device: usize, name: &str) {
        let trip_id = self.find_trip(device, name).trip.id;
        self.act(device, |session, _, environment| {
            session.remove_trip(trip_id, environment)
        });
    }

    fn list_names(&self, device: usize) -> Vec<String> {
        let mut names: Vec<_> = self.devices[device]
            .storage
            .trips
            .values()
            .map(|saved| saved.trip.name.to_string())
            .collect();
        names.sort();
        names
    }

    fn describe_trip(&self, device: usize, name: &str) -> TripSynchronization {
        let trip_id = self.find_trip(device, name).trip.id;
        self.devices[device]
            .session
            .describe_status()
            .trips
            .into_iter()
            .find(|trip| trip.trip_id == trip_id)
            .unwrap()
    }
}

/// A device without trips and travellers.
const EMPTY_DEVICE: DeviceContent<'static> = DeviceContent {
    name: "Phone",
    trips: &[],
    travellers: &[],
};

fn other_person(name: &str) -> TripAuthor {
    TripAuthor::OtherPerson {
        name: name.to_owned(),
    }
}

fn paired_device(name: &str) -> TripAuthor {
    TripAuthor::PairedDevice {
        name: name.to_owned(),
    }
}

fn create_traveller(name: &str) -> Traveller {
    Traveller::new(
        name.into(),
        NaiveDate::from_ymd_opt(1990, 1, 1).unwrap(),
        "NL".into(),
    )
}

#[test]
fn a_device_without_synchronization_sends_nothing() {
    let mut world = World::new(1);
    world.create_trip(0, "Rome");
    assert!(!world.devices[0].session.needs_relays());
    assert!(world.devices[0].storage.heads.is_empty());
    world.remove_trip(0, "Rome");
    assert_eq!(world.list_names(0), [""; 0]);
}

#[test]
fn a_trip_for_editing_stays_connected_in_both_directions() {
    let mut world = World::new(2);
    world.create_trip(0, "Rome");
    world.create_trip(0, "Secret");
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(1, access);
    world.synchronize();
    assert_eq!(world.list_names(1), ["Rome"]);

    world.rename_trip(1, "Rome", "Rome and Naples");
    world.synchronize();
    assert_eq!(world.list_names(0), ["Rome and Naples", "Secret"]);
    let trip = world.describe_trip(0, "Rome and Naples");
    assert_eq!(trip.creator, TripAuthor::ThisDevice);
    assert_eq!(trip.last_editor, other_person("Bob"));
    // The devices describe the same edit.
    let trip = world.describe_trip(1, "Rome and Naples");
    assert_eq!(trip.creator, other_person("Alice"));
    assert_eq!(trip.last_editor, TripAuthor::ThisDevice);
    let trip = world.describe_trip(0, "Rome and Naples");
    assert_eq!(trip.sharing, TripSharing::SharedByUser);

    world.restart(0);
    world.restart(1);
    world.rename_trip(0, "Rome and Naples", "Naples");
    world.synchronize();
    assert_eq!(world.list_names(1), ["Naples"]);
    assert_eq!(
        world.describe_trip(1, "Naples").sharing,
        TripSharing::ReceivedByLink
    );
}

#[test]
fn paired_devices_show_the_device_that_created_or_edited_a_trip() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    world.pair(0, 1);
    world.synchronize();
    world.rename_trip(1, "Rome", "Naples");
    world.synchronize();
    let trip = world.describe_trip(0, "Naples");
    assert_eq!(trip.creator, TripAuthor::ThisDevice);
    assert_eq!(trip.last_editor, paired_device("Phone"));
    let trip = world.describe_trip(1, "Naples");
    assert_eq!(trip.creator, paired_device("Laptop"));
    assert_eq!(trip.last_editor, TripAuthor::ThisDevice);

    // A new device name also applies to earlier edits.
    world.act(1, |session, storage, environment| {
        storage.use_content("Old phone", |content| {
            session.synchronize_everything(content, environment)
        })
    });
    world.synchronize();
    let trip = world.describe_trip(0, "Naples");
    assert_eq!(trip.last_editor, paired_device("Old phone"));

    // Another person sees the name of the user, who can choose it after the last edit, and not the
    // names of the devices.
    world.act(0, |session, _, environment| {
        session.set_editor_name("Alice Smith".to_owned(), environment)
    });
    let access = world.share_trip(0, "Naples", ShareRight::Edit);
    world.open_shared_trip(2, access);
    world.synchronize();
    let trip = world.describe_trip(2, "Naples");
    assert_eq!(trip.creator, other_person("Alice Smith"));
    assert_eq!(trip.last_editor, other_person("Alice Smith"));
    let trip = world.describe_trip(0, "Naples");
    assert_eq!(trip.last_editor, paired_device("Old phone"));

    // The creator stays the same when the trip gets new keys.
    let trip_id = world.find_trip(1, "Naples").trip.id;
    world.act(1, |session, _, environment| {
        session.stop_sharing_trip(trip_id, environment)
    });
    world.synchronize();
    let trip = world.describe_trip(1, "Naples");
    assert_eq!(trip.creator, paired_device("Laptop"));
}

#[test]
fn a_trip_for_viewing_cannot_be_edited() {
    let mut world = World::new(2);
    world.create_trip(0, "Rome");
    let access = world.share_trip(0, "Rome", ShareRight::View);
    world.open_shared_trip(1, access);
    world.synchronize();
    assert_eq!(
        world.describe_trip(1, "Rome").editability,
        TripEditability::ViewOnly
    );
    assert_eq!(
        world.try_rename_trip(1, "Rome", "Naples"),
        Err(SyncError::ReadOnlyTrip)
    );
    world.rename_trip(0, "Rome", "Milan");
    world.synchronize();
    assert_eq!(world.list_names(1), ["Milan"]);
    check_that_no_trip_is_overdue(&mut world, 2);
    world.set_online(1, false);
    world.synchronize();
    let start = world.clock;
    assert_eq!(
        read_delivery(&mut world, 1, "Milan", start),
        TripDelivery::OnTime
    );
    let end = start + CONFIRMATION_TIMEOUT;
    assert_eq!(
        read_delivery(&mut world, 1, "Milan", end),
        TripDelivery::Overdue
    );
    world.set_online(1, true);
    world.synchronize();

    // A later link for editing upgrades the same trip.
    let access = world.share_trip(0, "Milan", ShareRight::Edit);
    world.open_shared_trip(1, access);
    world.rename_trip(1, "Milan", "Turin");
    world.synchronize();
    assert_eq!(world.list_names(0), ["Turin"]);
    world.remove_trip(1, "Turin");
    world.synchronize();
    assert_eq!(world.list_names(1), [""; 0]);
    assert_eq!(world.list_names(0), ["Turin"]);
}

#[test]
fn simultaneous_edits_keep_both_copies_on_all_devices() {
    let mut world = World::new(2);
    world.create_trip(0, "Rome");
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(1, access);
    world.synchronize();

    world.devices[0].is_online = false;
    world.synchronize();
    world.rename_trip(0, "Rome", "Rome by Alice");
    world.rename_trip(1, "Rome", "Rome by Bob");
    world.synchronize();
    world.devices[0].is_online = true;
    world.synchronize();
    for device in 0..2 {
        assert_eq!(world.list_names(device), ["Rome by Alice", "Rome by Bob"]);
        assert!(world.describe_trip(device, "Rome by Bob").has_other_copies);
    }

    // After the removal of one copy, both people still have the other copy.
    world.remove_trip(1, "Rome by Bob");
    world.synchronize();
    for device in 0..2 {
        assert_eq!(world.list_names(device), ["Rome by Alice"]);
    }
}

#[test]
fn an_offline_device_without_edits_has_no_duplicates() {
    let mut world = World::new(2);
    world.create_trip(0, "Rome");
    world.pair(0, 1);
    world.synchronize();
    world.devices[1].is_online = false;
    world.synchronize();
    for name in ["Rome 1", "Rome 2", "Rome 3"] {
        let current = world.list_names(0).remove(0);
        world.rename_trip(0, &current, name);
        world.restart(0);
        world.synchronize();
    }
    world.devices[1].is_online = true;
    world.restart(1);
    world.synchronize();
    assert_eq!(world.list_names(1), ["Rome 3"]);
}

/// An edit of a trip waits for more edits, but the records for pairing do not wait.
#[test]
fn trip_uploads_wait_and_pairing_records_do_not() {
    let mut world = World::new(1);
    world.create_trip(0, "Rome");
    world.show_pairing_code(0);
    world.synchronize();

    world.rename_trip(0, "Rome", "Paris");
    let clock = world.clock;
    assert_eq!(world.devices[0].session.take_messages(clock), []);
    assert!(world.devices[0].session.next_send_time() > Some(clock));
    world.devices[0].session.flush_uploads();
    assert_eq!(world.devices[0].session.take_messages(clock).len(), 1);

    // A new device name changes the record of the device, which other devices read.
    world.act(0, |session, storage, environment| {
        storage.use_content("Server", |content| {
            session.synchronize_everything(content, environment)
        })
    });
    assert_ne!(world.devices[0].session.take_messages(clock), []);
    assert_eq!(world.devices[0].session.next_send_time(), None);
}

/// Returns whether a relay confirmed a trip in time, after the session ran at `clock`.
fn read_delivery(world: &mut World, device: usize, name: &str, clock: Duration) -> TripDelivery {
    world.devices[device].session.take_messages(clock);
    world.describe_trip(device, name).delivery
}

/// Checks that the relay confirmed all trips of the first `device_count` devices.
fn check_that_no_trip_is_overdue(world: &mut World, device_count: usize) {
    let end = world.clock + CONFIRMATION_TIMEOUT;
    for device in &mut world.devices[..device_count] {
        device.session.take_messages(end);
        for trip in device.session.describe_status().trips {
            assert_eq!(trip.delivery, TripDelivery::OnTime, "{trip:?}");
        }
    }
}

#[test]
fn a_trip_that_no_relay_confirms_becomes_overdue() {
    let mut world = World::new(1);
    world.show_pairing_code(0);
    world.create_trip(0, "Rome");
    world.synchronize();
    world.set_online(0, false);
    world.synchronize();
    let start = world.clock;
    assert_eq!(
        read_delivery(&mut world, 0, "Rome", start),
        TripDelivery::OnTime
    );
    assert_eq!(
        world.devices[0].session.next_timer_time(),
        Some(start + CONFIRMATION_TIMEOUT)
    );

    let end = start + CONFIRMATION_TIMEOUT;
    assert_eq!(
        read_delivery(&mut world, 0, "Rome", end),
        TripDelivery::Overdue
    );
    // An overdue trip needs no further timer.
    assert_eq!(world.devices[0].session.next_timer_time(), None);

    world.clock = end;
    world.set_online(0, true);
    world.synchronize();
    assert_eq!(
        world.describe_trip(0, "Rome").delivery,
        TripDelivery::OnTime
    );
}

#[test]
fn a_trip_that_the_relay_refuses_becomes_overdue() {
    let mut world = World::new(1);
    world.show_pairing_code(0);
    world.create_trip(0, "Rome");
    world.synchronize();

    world.rename_trip(0, "Rome", "Paris");
    let session = &mut world.devices[0].session;
    session.take_messages(world.clock);
    session.flush_uploads();
    let uploads = session.take_messages(world.clock);
    assert_eq!(uploads.len(), 1);
    let event: Value = serde_json::from_str(&uploads[0].1).unwrap();
    let refusal = json!(["OK", event[1]["id"], false, "blocked: not permitted"]).to_string();
    world.act(0, |session, _, environment| {
        Ok(session
            .receive_message(RELAY, &refusal, Duration::ZERO, environment)
            .change)
    });

    let end = world.clock + CONFIRMATION_TIMEOUT;
    assert_eq!(
        read_delivery(&mut world, 0, "Paris", end),
        TripDelivery::Overdue
    );
}

#[test]
fn one_pairing_action_connects_all_devices_and_all_objects() {
    let mut world = World::new(4);
    for (device, name) in ["A", "B", "C", "D"].into_iter().enumerate() {
        world.create_trip(device, name);
        world.act(device, |session, _, environment| {
            session.save_traveller(create_traveller(name), environment)
        });
    }
    world.pair(0, 1);
    world.pair(2, 3);
    world.synchronize();
    assert_eq!(world.list_names(1), ["A", "B"]);
    // Two groups become one group.
    world.pair(3, 0);
    world.synchronize();
    world.create_trip(2, "E");
    world.synchronize();
    for (device, device_name) in DEVICE_NAMES.into_iter().take(4).enumerate() {
        assert_eq!(world.list_names(device), ["A", "B", "C", "D", "E"]);
        assert_eq!(world.devices[device].storage.travellers.len(), 4);
        let status = world.devices[device].session.describe_status();
        assert!(status.is_uploaded);
        assert_eq!(status.device_name, device_name);
        let mut names: Vec<_> = status
            .paired_devices
            .into_iter()
            .map(|it| it.name)
            .collect();
        names.push(status.device_name);
        names.sort();
        assert_eq!(names, ["Desktop", "Laptop", "Phone", "Tablet"]);
    }
    // A trip that another person shares with one device appears on all devices.
    let traveller = world.devices[2]
        .storage
        .travellers
        .values()
        .find(|traveller| traveller.name == "A")
        .unwrap()
        .clone();
    world.act(2, |session, _, environment| {
        session.remove_traveller(traveller.id, environment)
    });
    world.remove_trip(1, "C");
    world.synchronize();
    for device in 0..4 {
        world.restart(device);
        assert_eq!(world.list_names(device), ["A", "B", "D", "E"]);
        assert_eq!(world.devices[device].storage.travellers.len(), 3);
    }
}

/// Returns a trip name that makes the trip too large for a relay.
fn create_oversized_name() -> String {
    // The blob is compressed, so the text must not repeat.
    (0..20_000_u64)
        .map(|number| number.wrapping_mul(0x9e37_79b9_7f4a_7c15).to_string())
        .collect()
}

#[test]
fn a_trip_that_is_too_large_does_not_start_the_synchronization() {
    let mut world = World::new(1);
    world.create_trip(0, "Rome");
    let mut saved = world.find_trip(0, "Rome");
    saved.trip.name = create_oversized_name().into();
    let result = world.try_act(0, |session, _, environment| {
        let (_, change) = session.share_trip(&saved, ShareRight::Edit, environment)?;
        Ok(change)
    });
    assert!(matches!(result, Err(SyncError::Client(_))));
    let session = &world.devices[0].session;
    assert_eq!(session.settings.scope, SynchronizationScope::Off);
    assert_eq!(session.group.client().list_spaces().count(), 0);
}

#[test]
fn a_trip_that_is_too_large_is_not_connected_after_a_pairing() {
    let mut world = World::new(1);
    world.create_trip(0, &create_oversized_name());
    world.devices[0].local_trip_count = 1;
    world.show_pairing_code(0);
    let status = world.devices[0].session.describe_status();
    assert!(status.synchronizes_everything);
    assert_eq!(status.trips, []);
}

#[test]
fn a_prepared_pairing_code_finds_the_trips_after_synchronization_starts() {
    let mut world = World::new(2);
    world.create_trip(0, "Rome");
    let mut invitation = None;
    world.act(0, |session, _, environment| {
        let (prepared, change) = session.prepare_pairing(environment)?;
        invitation = prepared;
        Ok(change)
    });
    assert!(!world.devices[0].session.needs_relays());
    let invitation = invitation.unwrap();
    world.act(1, |session, _, environment| {
        session.accept_invitation(invitation, &EMPTY_DEVICE, environment)
    });
    world.synchronize();
    assert_eq!(world.list_names(1), [""; 0]);
    world.act(0, |session, storage, environment| {
        storage.use_content("Laptop", |content| {
            session.synchronize_everything(content, environment)
        })
    });
    world.synchronize();
    assert_eq!(world.list_names(1), ["Rome"]);
}

#[test]
fn a_device_refuses_its_own_pairing_code() {
    let mut world = World::new(2);
    world.pair(0, 1);
    let code = world.show_pairing_code(0);
    assert_eq!(
        world.try_scan_pairing_code(0, &code),
        Err(SyncError::OwnPairingCode)
    );
    // The second pairing with the same device has no effect.
    let head_count = world.devices[1].storage.heads.len();
    world.pair(0, 1);
    assert_eq!(world.devices[1].storage.heads.len(), head_count);
}

#[test]
fn a_shared_trip_reaches_the_paired_devices_of_the_receiver() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    world.pair(1, 2);
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(1, access.clone());
    // Both paired devices open the link, and each of them shows the trip once.
    world.open_shared_trip(2, access);
    world.synchronize();
    assert_eq!(world.list_names(1), ["Rome"]);
    assert_eq!(world.list_names(2), ["Rome"]);
    world.remove_trip(2, "Rome");
    world.synchronize();
    assert_eq!(world.list_names(1), [""; 0]);
    assert_eq!(world.list_names(2), [""; 0]);
    assert_eq!(world.list_names(0), ["Rome"]);
}

#[test]
fn a_deletion_for_everyone_keeps_a_simultaneous_edit() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(1, access.clone());
    world.open_shared_trip(2, access);
    world.synchronize();
    world.devices[2].is_online = false;
    world.synchronize();
    let trip_id = world.find_trip(0, "Rome").trip.id;
    world.act(0, |session, _, environment| {
        session.delete_trip_for_everyone(trip_id, environment)
    });
    world.synchronize();
    assert_eq!(world.list_names(0), [""; 0]);
    assert_eq!(world.list_names(1), [""; 0]);

    world.rename_trip(2, "Rome", "Rome by Carol");
    world.devices[2].is_online = true;
    world.synchronize();
    for device in 0..3 {
        assert_eq!(world.list_names(device), ["Rome by Carol"]);
    }
}

#[test]
fn a_user_who_stops_sharing_keeps_a_private_trip() {
    let mut world = World::new(3);
    let trip_id = world.create_trip(0, "Rome");
    world.pair(0, 1);
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(2, access);
    world.synchronize();
    assert_eq!(world.list_names(2), ["Rome"]);
    world.act(0, |session, _, environment| {
        session.stop_sharing_trip(trip_id, environment)
    });
    world.synchronize();
    assert_eq!(world.list_names(2), [""; 0]);
    world.rename_trip(1, "Rome", "Naples");
    world.synchronize();
    assert_eq!(world.find_trip(0, "Naples").trip.id, trip_id);
    assert_eq!(
        world.describe_trip(1, "Naples").sharing,
        TripSharing::Private
    );
    assert_eq!(world.list_names(2), [""; 0]);
}

#[test]
fn a_trip_from_a_newer_app_cannot_be_edited() {
    let mut world = World::new(2);
    let trip_id = world.create_trip(0, "Rome");
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(1, access);
    world.synchronize();
    for value in [
        TripRecord {
            trip: world.find_trip(0, "Rome").trip,
            creator: Author::default(),
            editor: Author::default(),
            edited_at: 1,
        }
        .encode_with_schema(CURRENT_TRIP_SCHEMA_VERSION + 1),
        b"another format".to_vec(),
    ] {
        world.act(0, |session, _, environment| {
            let trip = &session.trips[&trip_id];
            let mut change = SessionChange::default();
            change.heads.push(session.group.client_mut().edit_copy(
                trip.space,
                trip.copy,
                Content::Value(value),
                environment,
            )?);
            session.update_content(environment, &mut change)?;
            Ok(change)
        });
        world.synchronize();
        // The device keeps the last version that it can read.
        assert_eq!(world.list_names(1), ["Rome"]);
        assert_eq!(
            world.try_rename_trip(1, "Rome", "Naples"),
            Err(SyncError::ReadOnlyTrip)
        );
    }
    let status = world.devices[1].session.describe_status();
    assert_eq!(status.trips_that_need_newer_app, 1);
}

#[test]
fn travellers_with_two_copies_have_the_same_ids_on_all_devices() {
    let mut world = World::new(2);
    let traveller = create_traveller("Alice");
    world.act(0, |session, _, environment| {
        session.save_traveller(traveller.clone(), environment)
    });
    world.pair(0, 1);
    world.synchronize();
    world.devices[1].is_online = false;
    world.synchronize();
    for (device, name) in ["Alice A", "Alice B"].into_iter().enumerate() {
        let edited = Traveller {
            name: name.into(),
            ..traveller.clone()
        };
        world.act(device, |session, _, environment| {
            session.save_traveller(edited, environment)
        });
    }
    world.devices[1].is_online = true;
    world.synchronize();
    let first = &world.devices[0].storage.travellers;
    let second = &world.devices[1].storage.travellers;
    assert_eq!(first.len(), 2);
    assert_eq!(first.get(&traveller.id), second.get(&traveller.id));
}

/// Performs random actions on four devices of two people. `World::check_storage` compares the
/// saved data with the open spaces after each step.
#[test]
fn random_histories_have_the_same_result_on_paired_devices() {
    for history in 1..=60 {
        let mut world = World::new(4);
        world.random_state = history;
        world.pair(0, 1);
        world.pair(2, 3);
        let mut choices = history;
        let mut choose = |limit: u64| {
            choices = choices
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from((choices >> 33) % limit).unwrap()
        };
        for step in 0..60 {
            let device = choose(4);
            let names = world.list_names(device);
            let name = (!names.is_empty()).then(|| names[choose(names.len() as u64)].clone());
            match (choose(8), name) {
                (0, _) => {
                    world.create_trip(device, &format!("Trip {step}"));
                }
                (1, _) => world.restart(device),
                (2, _) => world.devices[device].is_online ^= true,
                (3, Some(name)) => {
                    let access = world.share_trip(device, &name, ShareRight::Edit);
                    world.open_shared_trip((device + 2) % 4, access);
                }
                (4, Some(name)) => world.remove_trip(device, &name),
                (5, Some(name)) => {
                    let trip_id = world.find_trip(device, &name).trip.id;
                    world.act(device, |session, _, environment| {
                        session.stop_sharing_trip(trip_id, environment)
                    });
                }
                (_, Some(name)) => world.rename_trip(device, &name, &format!("Trip {step}")),
                _ => {}
            }
            if choose(2) == 0 {
                world.synchronize();
            }
        }
        world.synchronize_all();
        assert_eq!(
            world.list_names(0),
            world.list_names(1),
            "history {history}"
        );
        assert_eq!(
            world.list_names(2),
            world.list_names(3),
            "history {history}"
        );
        check_that_no_trip_is_overdue(&mut world, 4);
    }
}

#[test]
fn an_unpaired_device_keeps_its_trips_and_receives_no_later_changes() {
    let mut world = World::new(4);
    world.create_trip(0, "Rome");
    world.act(0, |session, _, environment| {
        session.save_traveller(create_traveller("Alice"), environment)
    });
    for device in 1..4 {
        world.pair(0, device);
    }
    world.synchronize();
    let access = world.share_trip(1, "Rome", ShareRight::Edit);
    world.create_trip(3, "Oslo");
    world.synchronize();
    let old_code = world.show_pairing_code(0);
    let old_session_settings = world.devices[1].storage.settings.clone();
    let old_heads: Vec<_> = world.devices[1].storage.heads.values().cloned().collect();

    world.unpair(0, 1);
    world.synchronize();
    // The unpaired device has no connection, and its trips and travellers are still there.
    let status = world.devices[1].session.describe_status();
    assert!(!status.synchronizes_everything);
    assert_eq!(status.editor_name, "Dave");
    assert!(!world.devices[1].session.needs_relays());
    assert!(world.devices[1].storage.heads.is_empty());
    assert_eq!(world.list_names(1), ["Oslo", "Rome"]);
    assert_eq!(world.devices[1].storage.travellers.len(), 1);
    assert_eq!(world.list_paired_devices(0), ["Desktop", "Tablet"]);
    assert_eq!(world.list_paired_devices(2), ["Desktop", "Laptop"]);

    // The other devices are still connected in all directions.
    world.rename_trip(2, "Oslo", "Bergen");
    world.create_trip(3, "Paris");
    world.rename_trip(1, "Rome", "Milan");
    world.synchronize();
    for device in [0, 2, 3] {
        world.restart(device);
        assert_eq!(world.list_names(device), ["Bergen", "Paris", "Rome"]);
    }
    assert_eq!(world.list_names(1), ["Milan", "Oslo"]);

    // The old keys and the old pairing code give access to the old versions only.
    world.devices[1].storage.settings = old_session_settings;
    let restored = Session::restore(world.devices[1].storage.settings.clone(), old_heads);
    let current_spaces: BTreeSet<_> = world.devices[0]
        .session
        .group
        .client()
        .list_spaces()
        .collect();
    let shared_space = access.derive_space_id();
    let unpaired_device_space = |space: &SpaceId| {
        let device = world.devices[0].session.group.find_device_of_space(*space);
        device.is_some() && device == restored.group.find_own_device_id()
    };
    for space in restored.group.client().list_spaces() {
        assert!(
            !current_spaces.contains(&space)
                || space == shared_space
                || unpaired_device_space(&space)
        );
    }
    world.devices[1].storage = Storage::default();
    world.restart(1);
    world.try_scan_pairing_code(1, &old_code).unwrap();
    world.synchronize();
    assert!(!world.list_names(1).contains(&"Paris".to_owned()));
    assert!(!world.list_names(1).contains(&"Bergen".to_owned()));
}

#[test]
fn an_offline_device_receives_the_new_keys_later_and_loses_no_edit() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    world.create_trip(0, "Oslo");
    world.pair(0, 1);
    world.pair(0, 2);
    world.synchronize();
    world.set_online(1, false);
    world.unpair(0, 2);
    world.rename_trip(0, "Rome", "Rome by Alice");
    world.synchronize();
    world.rename_trip(1, "Rome", "Rome by Bob");
    world.create_trip(1, "Paris");
    world.restart(1);
    world.rename_trip(1, "Oslo", "Bergen");
    // The device that created the new keys does not have to be online.
    world.set_online(0, false);
    world.set_online(1, true);
    world.set_online(0, true);
    for device in [0, 1] {
        assert_eq!(
            world.list_names(device),
            ["Bergen", "Paris", "Rome by Alice", "Rome by Bob"]
        );
    }
    assert_eq!(world.list_names(2), ["Oslo", "Rome"]);
}

#[test]
fn devices_that_unpair_two_devices_at_the_same_time_stay_connected() {
    let mut world = World::new(4);
    world.create_trip(0, "Rome");
    for device in 1..4 {
        world.pair(0, device);
    }
    world.synchronize();
    world.unpair(0, 2);
    world.unpair(1, 3);
    world.synchronize();
    world.rename_trip(1, "Rome", "Naples");
    world.synchronize();
    assert_eq!(world.list_names(0), ["Naples"]);
    assert_eq!(world.list_paired_devices(0), ["Phone"]);
    assert_eq!(world.list_paired_devices(1), ["Laptop"]);
    for device in [2, 3] {
        assert_eq!(world.list_names(device), ["Rome"]);
        assert_eq!(world.list_paired_devices(device), [""; 0]);
    }
}

#[test]
fn a_trip_that_is_shared_during_an_unpairing_keeps_its_link() {
    let mut world = World::new(4);
    world.create_trip(0, "Rome");
    world.pair(0, 1);
    world.pair(0, 2);
    world.synchronize();
    world.set_online(1, false);
    let access = world.share_trip(1, "Rome", ShareRight::Edit);
    world.unpair(0, 2);
    world.synchronize();
    world.set_online(1, true);
    world.open_shared_trip(3, access);
    world.synchronize();
    world.rename_trip(3, "Rome", "Naples");
    world.synchronize();
    for device in [0, 1, 3] {
        assert_eq!(world.list_names(device), ["Naples"]);
    }
}

#[test]
fn a_device_that_is_paired_again_has_no_duplicates() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    world.create_trip(0, "Oslo");
    world.act(1, |session, _, environment| {
        session.save_traveller(create_traveller("Alice"), environment)
    });
    world.pair(0, 1);
    world.pair(0, 2);
    world.synchronize();
    world.unpair(0, 1);
    world.synchronize();
    world.rename_trip(1, "Oslo", "Bergen");
    world.pair(2, 1);
    world.synchronize();
    for device in 0..3 {
        assert_eq!(world.list_names(device), ["Bergen", "Oslo", "Rome"]);
        assert_eq!(world.devices[device].storage.travellers.len(), 1);
        assert_eq!(world.list_paired_devices(device).len(), 2);
    }
    world.rename_trip(1, "Rome", "Naples");
    world.synchronize();
    assert_eq!(world.list_names(0), ["Bergen", "Naples", "Oslo"]);
}

#[test]
fn a_lost_device_that_is_paired_again_before_it_was_online_is_connected() {
    let mut world = World::new(2);
    world.create_trip(0, "Rome");
    world.pair(0, 1);
    world.synchronize();
    world.set_online(1, false);
    let code_of_unpaired_device = world.show_pairing_code(1);
    world.unpair(0, 1);
    world.synchronize();
    assert_eq!(
        world.try_scan_pairing_code(0, &code_of_unpaired_device),
        Err(SyncError::UnpairedDevice)
    );
    world.pair(0, 1);
    world.set_online(1, true);
    world.rename_trip(1, "Rome", "Naples");
    world.synchronize();
    assert_eq!(world.list_names(0), ["Naples"]);
    assert_eq!(world.list_paired_devices(0), ["Phone"]);
}

#[test]
fn groups_with_different_key_changes_become_one_group() {
    // The device that reads the code can have more, fewer or other key changes.
    for (showing_group, scanning_group) in [(true, false), (false, true), (true, true)] {
        let mut world = World::new(6);
        world.create_trip(0, "Rome");
        world.create_trip(2, "Oslo");
        world.pair(0, 1);
        world.pair(2, 3);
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
        world.rename_trip(3, "Rome", "Naples");
        world.synchronize();
        for device in 0..4 {
            assert_eq!(world.list_names(device), ["Naples", "Oslo"]);
            assert_eq!(world.list_paired_devices(device).len(), 3);
        }
        world.unpair(3, 0);
        world.synchronize();
        world.rename_trip(1, "Oslo", "Bergen");
        world.synchronize();
        assert_eq!(world.list_names(0), ["Naples", "Oslo"]);
        for device in 1..4 {
            assert_eq!(world.list_names(device), ["Bergen", "Naples"]);
            assert_eq!(world.list_paired_devices(device).len(), 2);
        }
    }
}

#[test]
fn paired_devices_have_one_user() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    world.create_trip(1, "Oslo");
    let access = world.share_trip(1, "Oslo", ShareRight::Edit);
    world.pair(0, 1);
    world.synchronize();
    // The last name applies on both devices, also after a restart.
    for device in 0..2 {
        world.restart(device);
        let status = world.devices[device].session.describe_status();
        assert_eq!(status.editor_name, "Bob");
    }
    world.act(0, |session, _, environment| {
        session.set_editor_name("Robert".to_owned(), environment)
    });
    world.synchronize();
    world.rename_trip(1, "Oslo", "Bergen");
    world.open_shared_trip(2, access);
    world.synchronize();
    assert_eq!(
        world.describe_trip(2, "Bergen").last_editor,
        other_person("Robert")
    );
    let users: BTreeSet<_> = (0..2)
        .map(|device| world.devices[device].session.describe_author().user)
        .collect();
    assert_eq!(users.len(), 1);

    // An unpaired device keeps the name and has a new user ID at the next pairing.
    world.unpair(0, 1);
    world.synchronize();
    let status = world.devices[1].session.describe_status();
    assert_eq!(status.editor_name, "Robert");
    world.share_trip(1, "Bergen", ShareRight::Edit);
    let user = world.devices[1].session.describe_author().user;
    assert!(!users.contains(&user));
}

#[test]
fn two_people_with_the_same_name_have_a_code() {
    let mut world = World::new(3);
    for device in 0..3 {
        world.act(device, |session, _, environment| {
            session.set_editor_name("Alex".to_owned(), environment)
        });
    }
    world.create_trip(0, "Rome");
    let access = world.share_trip(0, "Rome", ShareRight::Edit);
    world.open_shared_trip(1, access.clone());
    world.open_shared_trip(2, access);
    world.synchronize();
    assert_eq!(
        world.describe_trip(2, "Rome").last_editor,
        other_person("Alex")
    );
    world.rename_trip(1, "Rome", "Naples");
    world.synchronize();
    let describe_person = |device: usize| {
        let author = world.devices[device].session.describe_author();
        other_person(&format!("Alex ({})", author.user.create_short_code()))
    };
    let trip = world.describe_trip(2, "Naples");
    assert_eq!(trip.creator, describe_person(0));
    assert_eq!(trip.last_editor, describe_person(1));
    // One name is enough next to the edit of the user.
    let trip = world.describe_trip(1, "Naples");
    assert_eq!(trip.creator, other_person("Alex"));
}

/// Performs random actions on the devices of one user, who pairs and unpairs them. No device loses
/// a trip.
///
/// If all devices are online during each pairing, the devices also agree about the pairings, and
/// paired devices have the same trips.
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
        let mut last_names = BTreeSet::new();
        for step in 0..50 {
            let device = choose(4);
            let other = (device + 1 + choose(3)) % 4;
            let names = world.list_names(device);
            let name = (!names.is_empty()).then(|| names[choose(names.len() as u64)].clone());
            let new_name = format!("Trip {step}");
            match (choose(8), name) {
                (0, _) => {
                    world.create_trip(device, &new_name);
                    last_names.insert(new_name);
                }
                (1, _) => world.restart(device),
                (2, _) => world.devices[device].is_online ^= true,
                (3 | 4, _) => {
                    if completes_pairings {
                        world.synchronize_all();
                    }
                    let code = world.show_pairing_code(device);
                    let result = world.try_scan_pairing_code(other, &code);
                    assert!(matches!(result, Ok(()) | Err(SyncError::UnpairedDevice)));
                    if completes_pairings {
                        world.synchronize_all();
                    }
                }
                (5, _)
                    if world.devices[other]
                        .session
                        .group
                        .find_own_device_id()
                        .is_some() =>
                {
                    world.unpair(device, other);
                }
                (_, Some(name)) => {
                    world.rename_trip(device, &name, &new_name);
                    last_names.remove(&name);
                    last_names.insert(new_name);
                }
                _ => {}
            }
            if choose(2) == 0 {
                world.synchronize();
            }
        }
        world.synchronize_all();
        let names: Vec<_> = (0..4).map(|device| world.list_names(device)).collect();
        for name in last_names {
            assert!(
                names.iter().any(|names| names.contains(&name)),
                "history {history} lost {name}"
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
                    assert_eq!(names[first], names[second], "history {history}");
                }
            }
        }
    }
}

#[test]
fn random_unpairings_keep_the_other_devices_connected() {
    check_random_unpairings(1..=25, true);
}

#[test]
fn random_unpairings_during_a_pairing_lose_no_trip() {
    check_random_unpairings(26..=50, false);
}

#[test]
fn a_device_can_be_paired_again_after_an_unpairing_during_its_pairing() {
    let mut world = World::new(3);
    world.create_trip(0, "Rome");
    world.create_trip(2, "Oslo");
    world.pair(0, 1);
    world.synchronize();
    // The first device replaces its keys before it receives the record of the third device.
    let code = world.show_pairing_code(0);
    world.unpair(0, 1);
    world.try_scan_pairing_code(2, &code).unwrap();
    world.synchronize();
    assert_eq!(world.list_names(0), ["Rome"]);
    world.pair(0, 2);
    world.synchronize();
    for device in [0, 2] {
        assert_eq!(world.list_names(device), ["Oslo", "Rome"]);
    }
    assert_eq!(world.list_paired_devices(0), ["Tablet"]);
    assert_eq!(world.list_paired_devices(2), ["Laptop"]);
}

/// The earlier format has other fields. Its trips stay on the device, and the user connects the
/// device again.
#[test]
fn settings_in_an_earlier_format_do_not_start_the_synchronization() {
    let settings = json!({
        "mode": {"Everything": [1, 2, 3]},
        "editor_name": "Alice",
    });
    assert_eq!(
        serde_json::from_value::<SynchronizationSettings>(settings).unwrap(),
        SynchronizationSettings::default()
    );
    let mut world = World::new(1);
    world.show_pairing_code(0);
    let settings = &world.devices[0].storage.settings;
    let saved = serde_json::to_string(settings).unwrap();
    assert_eq!(
        &serde_json::from_str::<SynchronizationSettings>(&saved).unwrap(),
        settings
    );
}

/// The fixture contains the settings and the heads that two paired devices saved. An app with
/// another format of this data would lose the trips or the pairing of its users.
#[test]
fn paired_devices_continue_with_their_saved_state() {
    let saved: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/paired_devices.json")).unwrap();
    let mut world = World::new(2);
    // The new changes must not have the random IDs or the times of the saved objects.
    world.now = 2_000;
    world.random_state = 1_000_000;
    for (device, state) in saved.into_iter().enumerate() {
        let heads: Vec<SavedHead> = serde_json::from_value(state["heads"].clone()).unwrap();
        world.devices[device].storage = Storage {
            settings: serde_json::from_str(state["settings"].as_str().unwrap()).unwrap(),
            heads: heads
                .into_iter()
                .map(|head| ((head.space, head.slot), head))
                .collect(),
            ..Storage::default()
        };
        world.restart(device);
        // The saved settings have the user ID next to the keys.
        let saved_settings: Value =
            serde_json::from_str(state["settings"].as_str().unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(world.devices[device].storage.settings.user).unwrap(),
            saved_settings["scope"]["Everything"]["user"]
        );
    }
    for device in &world.devices {
        let mut names: Vec<_> = device
            .storage
            .trips
            .values()
            .map(|saved| saved.trip.name.clone())
            .collect();
        names.sort();
        assert_eq!(names, ["Paris", "Rome"]);
        assert_eq!(device.storage.travellers.len(), 1);
    }
    assert_eq!(world.list_paired_devices(0), ["Phone"]);
    assert_eq!(world.list_paired_devices(1), ["Laptop"]);

    world.synchronize_all();
    world.rename_trip(1, "Rome", "Roma");
    world.synchronize_all();
    world.find_trip(0, "Roma");
}
