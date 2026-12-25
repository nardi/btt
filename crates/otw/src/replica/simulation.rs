//! A simulation of the ownership rules.
//!
//! The simulation runs random histories on several devices and compares the copies on each device
//! with the recorded edit history.

use std::collections::{BTreeMap, BTreeSet};

use rand::{Rng, SeedableRng, rngs::StdRng};

use super::{Content, CopyId, Environment, ObjectId, Replica, SlotId, Version, VersionMap};

/// The number that a test stores as the value of an object.
type Value = u64;

/// The versions in one store, by slot.
type Store = BTreeMap<SlotId, Version>;

/// The default number of histories in each scenario. The environment variable `OTW_HISTORIES`
/// replaces it.
const DEFAULT_HISTORIES: u64 = 3_000;

/// The events that a scenario adds to edits, deletions and incomplete synchronization.
#[derive(Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Each field adds an independent fault to the simulation."
)]
struct Scenario {
    /// Devices restart, so that their run slots are empty.
    restarts: bool,
    /// Data folders are copied to other devices, and backups replace the data of a device.
    copied_data: bool,
    /// Devices remove slots from the store when a head in the store includes them.
    removal: bool,
    /// A copied data folder contains the run slots, which breaks the slot rule on purpose.
    saved_run_slots: bool,
}

/// How much of a synchronization succeeds.
#[derive(Clone, Copy, PartialEq)]
enum Completeness {
    Full,
    Partial,
}

/// The number of slots and heads after a history.
#[derive(Default)]
struct Totals {
    store_slots: usize,
    heads: usize,
}

/// Devices, stores and the recorded edit history of one simulation.
struct Simulation {
    random: StdRng,
    scenario: Scenario,
    devices: Vec<Replica>,
    backups: Vec<Replica>,
    stores: [Store; 2],
    now: u64,
    last_value: Value,
    /// The values that each value replaces, directly or indirectly.
    replaced_values: BTreeMap<Value, BTreeSet<Value>>,
    /// The values that a deletion is based on.
    deleted_values: BTreeSet<Value>,
}

fn value_in(version: &Version) -> Value {
    match &version.content {
        Content::Value(bytes) => Value::from_be_bytes(bytes.as_slice().try_into().unwrap()),
        Content::Deletion => panic!("A copy cannot be a deletion."),
    }
}

fn content_of(value: Value) -> Content {
    Content::Value(value.to_be_bytes().to_vec())
}

fn collect_copies(replica: &Replica) -> BTreeMap<CopyId, Version> {
    replica
        .list_copies()
        .map(|(copy, version)| (copy, version.clone()))
        .collect()
}

/// Writes a version and adds it to the replica, like a client does.
fn write_version(
    replica: &mut Replica,
    object: ObjectId,
    based_on: VersionMap,
    content: Content,
    environment: &mut Environment,
) -> Version {
    let version = replica.prepare_version(object, based_on, content, environment);
    receive_version(replica, version.clone(), environment);
    version
}

fn edit_copy(
    replica: &mut Replica,
    base: &Version,
    content: Content,
    environment: &mut Environment,
) -> Version {
    let based_on = base.based_on.clone();
    write_version(replica, base.object, based_on, content, environment)
}

fn receive_version(replica: &mut Replica, version: Version, environment: &mut Environment) {
    replica.insert_version(version, || CopyId(environment.create_random_bytes()));
}

/// Stores a version, unless the slot has the same or a higher sequence.
fn publish_version(store: &mut Store, version: &Version) {
    let is_newer = store
        .get(&version.slot)
        .is_none_or(|current| current.sequence < version.sequence);
    if is_newer {
        store.insert(version.slot, version.clone());
    }
}

/// Removes each slot whose version is included in another version that is in the store and is a head
/// on the device.
fn remove_old_slots(store: &mut Store, device: &Replica) {
    let confirmed_heads: Vec<Version> = store
        .values()
        .filter(|version| device.list_heads().any(|(_, head)| head == *version))
        .cloned()
        .collect();
    store.retain(|_, version| {
        !confirmed_heads
            .iter()
            .any(|head| head != version && head.includes_version(version))
    });
}

impl Simulation {
    fn new(seed: u64, scenario: Scenario) -> Self {
        let mut random = StdRng::seed_from_u64(seed);
        let devices = vec![Replica::default(); random.random_range(2..=5)];
        Self {
            random,
            scenario,
            devices,
            backups: Vec::new(),
            stores: [Store::new(), Store::new()],
            now: 1_000_000,
            last_value: 0,
            replaced_values: BTreeMap::new(),
            deleted_values: BTreeSet::new(),
        }
    }

    /// Performs an operation on one device.
    fn change_device<Output>(
        &mut self,
        device: usize,
        operation: impl FnOnce(&mut Replica, &mut Environment) -> Output,
    ) -> Output {
        let random = &mut self.random;
        let mut environment = Environment {
            // The clock of each device has a different error.
            now: self.now + device as u64 * 40,
            fill_random_bytes: &mut |bytes| random.fill(bytes),
        };
        operation(&mut self.devices[device], &mut environment)
    }

    /// Downloads and uploads the versions of one device in random order.
    fn synchronize(&mut self, device: usize, store: usize, completeness: Completeness) {
        let is_full = completeness == Completeness::Full;
        let mut downloads: Vec<Version> = self.stores[store].values().cloned().collect();
        for index in (1..downloads.len()).rev() {
            downloads.swap(index, self.random.random_range(0..=index));
        }
        if !is_full {
            downloads.truncate(self.random.random_range(0..=downloads.len()));
        }
        self.change_device(device, |replica, environment| {
            for version in downloads {
                receive_version(replica, version, environment);
            }
        });
        if !is_full && self.random.random_bool(0.3) {
            return;
        }
        for (_, head) in self.devices[device].list_heads() {
            if is_full || self.random.random_bool(0.8) {
                publish_version(&mut self.stores[store], head);
            }
        }
        if self.scenario.removal {
            remove_old_slots(&mut self.stores[store], &self.devices[device]);
        }
    }

    /// Synchronizes a device with one store, and checks that each open copy contains the same value
    /// or a value that replaces it.
    fn synchronize_partially(&mut self, device: usize) {
        let copies_before = collect_copies(&self.devices[device]);
        let store = self.random.random_range(0..2);
        self.synchronize(device, store, Completeness::Partial);
        let copies_after = collect_copies(&self.devices[device]);
        for (copy, before) in copies_before {
            if let Some(after) = copies_after.get(&copy) {
                let (before, after) = (value_in(&before), value_in(after));
                assert!(before == after || self.replaced_values[&after].contains(&before));
            }
        }
    }

    /// Creates an object, or edits or deletes a random copy.
    fn write_random_version(&mut self, device: usize) {
        let copies: Vec<(CopyId, Version)> =
            collect_copies(&self.devices[device]).into_iter().collect();
        self.last_value += 1;
        let value = self.last_value;
        if copies.is_empty() || self.random.random_bool(0.03) {
            self.replaced_values.insert(value, BTreeSet::new());
            self.change_device(device, |replica, environment| {
                let object = ObjectId(environment.create_random_bytes());
                let content = content_of(value);
                write_version(replica, object, VersionMap::new(), content, environment);
            });
            return;
        }
        let (copy, base) = &copies[self.random.random_range(0..copies.len())];
        let mut replaced_values = self.replaced_values[&value_in(base)].clone();
        replaced_values.insert(value_in(base));
        if self.random.random_bool(0.08) {
            self.deleted_values.extend(replaced_values);
            self.change_device(device, |replica, environment| {
                edit_copy(replica, base, Content::Deletion, environment);
            });
            return;
        }
        self.replaced_values.insert(value, replaced_values);
        self.change_device(device, |replica, environment| {
            edit_copy(replica, base, content_of(value), environment);
        });
        assert_eq!(
            value_in(&collect_copies(&self.devices[device])[copy]),
            value,
            "An edit must stay in the copy that the user edited."
        );
    }

    fn copy_data_folder(&mut self, device: usize) {
        let mut copied_data = self.devices[device].clone();
        if !self.scenario.saved_run_slots {
            copied_data.run_slots.clear();
        }
        if self.random.random_bool(0.5) && self.devices.len() < 8 {
            self.devices.push(copied_data);
        } else {
            self.backups.push(copied_data);
        }
    }

    /// Replaces the data of a device with a random backup.
    ///
    /// The device synchronizes first, because a backup discards edits that are only on the device.
    fn restore_backup(&mut self, device: usize) {
        for store in 0..self.stores.len() {
            self.synchronize(device, store, Completeness::Full);
        }
        let backup = self.random.random_range(0..self.backups.len());
        self.devices[device] = self.backups[backup].clone();
    }

    fn run_random_event(&mut self) {
        self.now += self.random.random_range(0..3);
        let device = self.random.random_range(0..self.devices.len());
        let Scenario {
            restarts,
            copied_data,
            ..
        } = self.scenario;
        match self.random.random_range(0..10) {
            0..=4 => self.write_random_version(device),
            5 if copied_data && self.random.random_bool(0.4) => self.copy_data_folder(device),
            6 if copied_data && !self.backups.is_empty() && self.random.random_bool(0.3) => {
                self.restore_backup(device);
            }
            7 if restarts && self.random.random_bool(0.3) => self.devices[device].run_slots.clear(),
            _ => self.synchronize_partially(device),
        }
    }

    fn synchronize_all_devices(&mut self) {
        for _ in 0..4 {
            for device in 0..self.devices.len() {
                for store in 0..self.stores.len() {
                    self.synchronize(device, store, Completeness::Full);
                }
            }
        }
    }

    /// Reports whether each device has exactly one copy for each value that no edit or deletion
    /// replaces.
    fn has_expected_copies(&self) -> bool {
        let mut expected_values: BTreeSet<Value> = self.replaced_values.keys().copied().collect();
        for value in self.replaced_values.values().flatten() {
            expected_values.remove(value);
        }
        for value in &self.deleted_values {
            expected_values.remove(value);
        }
        self.devices.iter().all(|device| {
            let copies = collect_copies(device);
            let values: BTreeSet<Value> = copies.values().map(value_in).collect();
            values == expected_values && copies.len() == expected_values.len()
        })
    }
}

/// Runs one history. Returns `None` when the copies on a device are wrong.
fn run_history(seed: u64, scenario: Scenario) -> Option<Totals> {
    let mut simulation = Simulation::new(seed, scenario);
    for _ in 0..simulation.random.random_range(5..80) {
        simulation.run_random_event();
    }
    simulation.synchronize_all_devices();
    simulation.has_expected_copies().then(|| Totals {
        store_slots: simulation.stores[0].len(),
        heads: simulation.devices[0].list_heads().count(),
    })
}

/// Runs all histories of a scenario and checks the result of each one.
fn check_scenario(scenario: Scenario) -> Totals {
    let mut totals = Totals::default();
    let histories =
        std::env::var("OTW_HISTORIES").map_or(DEFAULT_HISTORIES, |number| number.parse().unwrap());
    for seed in 0..histories {
        let history = run_history(seed, scenario)
            .unwrap_or_else(|| panic!("The copies are wrong for seed {seed}."));
        totals.store_slots += history.store_slots;
        totals.heads += history.heads;
    }
    totals
}

#[cfg(test)]
mod tests {
    //! Each test runs many random histories of one scenario.

    /// Edits, deletions and incomplete synchronization lose no value.
    #[test]
    fn edits_and_deletions_converge() {
        super::check_scenario(super::Scenario::default());
    }

    /// A device creates new slots after a restart, and no value is lost.
    #[test]
    fn restarts_converge() {
        super::check_scenario(super::Scenario {
            restarts: true,
            ..super::Scenario::default()
        });
    }

    /// Copied data folders and restored backups lose no value.
    #[test]
    fn copied_data_converges() {
        super::check_scenario(super::Scenario {
            restarts: true,
            copied_data: true,
            ..super::Scenario::default()
        });
    }

    /// A store that removes old slots contains one slot for each head.
    #[test]
    fn removal_leaves_one_slot_for_each_head() {
        let totals = super::check_scenario(super::Scenario {
            restarts: true,
            copied_data: true,
            removal: true,
            ..super::Scenario::default()
        });
        assert_eq!(totals.store_slots, totals.heads);
    }

    /// The simulation finds the fault of a device that saves its run slots.
    #[test]
    fn simulation_detects_saved_run_slots() {
        let scenario = super::Scenario {
            copied_data: true,
            saved_run_slots: true,
            ..super::Scenario::default()
        };
        // A history with this fault fails an assertion or ends with wrong copies.
        let detects_fault = (0..1_000).any(|seed| {
            !matches!(
                std::panic::catch_unwind(|| super::run_history(seed, scenario)),
                Ok(Some(_))
            )
        });
        assert!(detects_fault);
    }
}
