//! A simulation of several devices that use [`Client`] with stores in memory.
//!
//! The simulation interrupts a device after each storage or network operation. At the end, all
//! devices synchronize, and the test compares the copies on each device with the saved edits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use otw::{
    Client, ConnectionId, Content, CopyId, Environment, ObjectId, SlotId, SpaceAccess, SpaceId,
    SpaceSecret, StorageChange, StoredHead, TransportCommand, TransportEvent, Version,
    memory_store::MemoryStore,
};
use rand::{Rng, SeedableRng, rngs::StdRng};

/// The default number of histories. The environment variable `OTW_HISTORIES` replaces it.
const DEFAULT_HISTORIES: u64 = 600;
const STORE_COUNT: usize = 2;

type Value = u64;

fn create_access() -> SpaceAccess {
    SpaceAccess::Editor(SpaceSecret::from_bytes([1; 32]))
}

fn value_in(version: &Version) -> Value {
    match &version.content {
        Content::Value(bytes) => Value::from_be_bytes(bytes.as_slice().try_into().unwrap()),
        Content::Deletion => panic!("A copy cannot be a deletion."),
    }
}

/// A device with its saved data. A crash discards everything except `saved_heads`.
struct Device {
    client: Client,
    saved_heads: BTreeMap<SlotId, StoredHead>,
    unsaved_changes: VecDeque<StorageChange>,
    /// The commands that the transport of each store has not performed yet.
    commands: [VecDeque<TransportCommand>; STORE_COUNT],
}

impl Device {
    fn start(saved_heads: BTreeMap<SlotId, StoredHead>) -> Self {
        let mut client = Client::default();
        client.add_space(create_access(), saved_heads.values().cloned().collect());
        Self {
            client,
            saved_heads,
            unsaved_changes: VecDeque::new(),
            commands: Default::default(),
        }
    }

    /// Saves the oldest change and returns it.
    fn save_change(&mut self) -> Option<StorageChange> {
        let change = self.unsaved_changes.pop_front()?;
        for slot in &change.replaced_slots {
            self.saved_heads.remove(slot);
        }
        let slot = change.head.version.slot;
        self.saved_heads.insert(slot, change.head.clone());
        Some(change)
    }

    fn queue_commands(&mut self) {
        for (connection, command) in self.client.list_commands() {
            self.commands[connection.0 as usize].push_back(command);
        }
    }
}

/// Whether crashes and lost connections interrupt the operations.
#[derive(Clone, Copy, PartialEq)]
enum Interruptions {
    Random,
    Never,
}

struct Simulation {
    interruptions: Interruptions,
    random: StdRng,
    space: SpaceId,
    devices: Vec<Device>,
    stores: [MemoryStore; STORE_COUNT],
    now: u64,
    last_value: Value,
    /// The saved values, with the values that each one replaces directly or indirectly.
    replaced_values: BTreeMap<Value, BTreeSet<Value>>,
    /// The values that a saved deletion replaces.
    deleted_values: BTreeSet<Value>,
    /// The values that a crash can discard, because the device has not saved them.
    unsaved_values: BTreeMap<Value, BTreeSet<Value>>,
}

impl Simulation {
    fn new(seed: u64) -> Self {
        let mut random = StdRng::seed_from_u64(seed);
        let device_count = random.random_range(2..=3);
        // Some faults only occur in a long run of the application, so half of the histories have no
        // interruptions.
        let interruptions = if random.random_bool(0.5) {
            Interruptions::Random
        } else {
            Interruptions::Never
        };
        Self {
            interruptions,
            random,
            space: create_access().derive_space_id(),
            devices: (0..device_count)
                .map(|_| Device::start(BTreeMap::new()))
                .collect(),
            stores: Default::default(),
            now: 1_000_000,
            last_value: 0,
            replaced_values: BTreeMap::new(),
            deleted_values: BTreeSet::new(),
            unsaved_values: BTreeMap::new(),
        }
    }

    fn is_interrupted(&mut self, probability: f64) -> bool {
        self.interruptions == Interruptions::Random && self.random.random_bool(probability)
    }

    fn change_client<Output>(
        &mut self,
        device: usize,
        operation: impl FnOnce(&mut Client, &mut Environment) -> Output,
    ) -> Output {
        let random = &mut self.random;
        let mut environment = Environment {
            now: self.now + device as u64 * 40,
            fill_random_bytes: &mut |bytes| random.fill(bytes),
        };
        operation(&mut self.devices[device].client, &mut environment)
    }

    /// Creates an object, or edits or deletes a random copy.
    fn write_random_version(&mut self, device: usize) {
        let space = self.space;
        let copies: Vec<(CopyId, Value)> = self.devices[device]
            .client
            .list_copies(space)
            .map(|(copy, version)| (copy, value_in(version)))
            .collect();
        self.last_value += 1;
        let value = self.last_value;
        let bytes = value.to_be_bytes().to_vec();
        let change = if copies.is_empty() || self.random.random_bool(0.1) {
            self.unsaved_values.insert(value, BTreeSet::new());
            self.change_client(device, |client, environment| {
                let object = ObjectId(environment.create_random_bytes());
                client.create_object(space, object, CopyId(object.0), bytes, environment)
            })
        } else {
            let (copy, base) = copies[self.random.random_range(0..copies.len())];
            let mut replaced = self
                .replaced_values
                .get(&base)
                .or_else(|| self.unsaved_values.get(&base))
                .unwrap()
                .clone();
            replaced.insert(base);
            self.unsaved_values.insert(value, replaced);
            let content = if self.random.random_bool(0.1) {
                Content::Deletion
            } else {
                Content::Value(bytes)
            };
            self.change_client(device, |client, environment| {
                client.edit_copy(space, copy, content, environment)
            })
        };
        self.devices[device]
            .unsaved_changes
            .push_back(change.unwrap());
        // The number of a deletion is not in its content, so the test saves it immediately.
        while self.devices[device]
            .unsaved_changes
            .back()
            .is_some_and(|change| change.head.version.content == Content::Deletion)
        {
            let is_last = self.devices[device].unsaved_changes.len() == 1;
            self.save_change(device);
            if is_last {
                let replaced = self.unsaved_values.remove(&value).unwrap();
                self.deleted_values.extend(replaced);
            }
        }
    }

    /// Saves the oldest change of a device. The application then confirms it, unless the device
    /// stops between the two operations.
    fn save_change(&mut self, device: usize) {
        let Some(change) = self.devices[device].save_change() else {
            return;
        };
        if let Content::Value(_) = change.head.version.content {
            let value = value_in(&change.head.version);
            if let Some(replaced) = self.unsaved_values.remove(&value) {
                self.replaced_values.insert(value, replaced);
            }
        }
        if self.is_interrupted(0.05) {
            self.stop_device(device);
            return;
        }
        self.devices[device].client.confirm_storage(&change);
        self.devices[device].queue_commands();
    }

    /// Starts the application again with the saved data.
    fn stop_device(&mut self, device: usize) {
        let saved_heads = std::mem::take(&mut self.devices[device].saved_heads);
        self.devices[device] = Device::start(saved_heads);
    }

    fn connect(&mut self, device: usize, store: usize) {
        let connection = connection_of(store);
        let device = &mut self.devices[device];
        device.commands[store].clear();
        device.client.add_connection(connection);
        device.queue_commands();
    }

    /// Performs the oldest command of a device, and reports all blobs or only a part of them.
    fn perform_command(&mut self, device: usize, store: usize) {
        let Some(command) = self.devices[device].commands[store].pop_front() else {
            return;
        };
        if let TransportCommand::Publish { space, blob, .. } = &command {
            let version = otw::space::open_blob(&create_access(), blob).unwrap();
            assert_eq!(*space, self.space);
            if version.content != Content::Deletion {
                assert!(
                    self.replaced_values.contains_key(&value_in(&version)),
                    "A device must not publish a version that it has not saved."
                );
            }
        }
        let events = self.stores[store].perform_command(command);
        for event in events {
            if self.is_interrupted(0.02) {
                self.receive_event(device, store, &TransportEvent::Disconnected);
                self.devices[device].commands[store].clear();
                return;
            }
            self.receive_event(device, store, &event);
        }
    }

    fn receive_event(&mut self, device: usize, store: usize, event: &TransportEvent) {
        let change = self
            .change_client(device, |client, environment| {
                client.receive_event(connection_of(store), event, environment)
            })
            .unwrap();
        self.devices[device].unsaved_changes.extend(change);
        self.devices[device].queue_commands();
    }

    /// Sends the blobs in a store to a device that is connected to it, in random order.
    fn send_blobs(&mut self, device: usize, store: usize) {
        let mut events = self.stores[store].list_blobs(&[self.space]);
        while !events.is_empty() {
            let event = events.swap_remove(self.random.random_range(0..events.len()));
            self.receive_event(device, store, &event);
        }
    }

    fn run_random_event(&mut self) {
        self.now += self.random.random_range(0..3);
        let device = self.random.random_range(0..self.devices.len());
        let store = self.random.random_range(0..STORE_COUNT);
        match self.random.random_range(0..12) {
            0..=2 => self.write_random_version(device),
            3..=5 => self.save_change(device),
            6..=8 => self.perform_command(device, store),
            // A new connection discards the commands that the transport has not performed.
            9 if self.random.random_bool(0.3) => self.connect(device, store),
            10 => self.send_blobs(device, store),
            _ if self.is_interrupted(0.3) => self.stop_device(device),
            // The store loses its data.
            _ if self.random.random_bool(0.1) => self.stores[store] = MemoryStore::default(),
            _ => {}
        }
    }

    /// Performs all remaining operations.
    fn synchronize_all_devices(&mut self) {
        self.interruptions = Interruptions::Never;
        for _ in 0..3 {
            for device in 0..self.devices.len() {
                for store in 0..STORE_COUNT {
                    while !self.devices[device].unsaved_changes.is_empty() {
                        self.save_change(device);
                    }
                    self.connect(device, store);
                    while self.devices[device]
                        .commands
                        .iter()
                        .any(|commands| !commands.is_empty())
                        || !self.devices[device].unsaved_changes.is_empty()
                    {
                        self.perform_command(device, 0);
                        self.perform_command(device, 1);
                        self.save_change(device);
                    }
                }
            }
        }
    }

    fn check_copies(&self) {
        let mut expected_values: BTreeSet<Value> = self.replaced_values.keys().copied().collect();
        for value in self.replaced_values.values().flatten() {
            expected_values.remove(value);
        }
        for value in &self.deleted_values {
            expected_values.remove(value);
        }
        for device in &self.devices {
            let values: Vec<Value> = device
                .client
                .list_copies(self.space)
                .map(|(_, version)| value_in(version))
                .collect();
            assert_eq!(values.len(), expected_values.len());
            assert_eq!(BTreeSet::from_iter(values), expected_values);
        }
    }
}

fn connection_of(store: usize) -> ConnectionId {
    ConnectionId(u32::try_from(store).unwrap())
}

#[test]
fn saved_edits_survive_crashes_and_lost_connections() {
    let histories =
        std::env::var("OTW_HISTORIES").map_or(DEFAULT_HISTORIES, |number| number.parse().unwrap());
    for seed in 0..histories {
        println!("Seed: {seed}");
        let mut simulation = Simulation::new(seed);
        for _ in 0..simulation.random.random_range(10..120) {
            simulation.run_random_event();
        }
        simulation.synchronize_all_devices();
        simulation.check_copies();
    }
}
