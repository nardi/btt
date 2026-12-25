//! The ownership rules.
//!
//! Contains [`Version`], a saved state of an object, and [`Replica`], the versions that a device
//! stores. All concurrency logic of the crate is in this module, so that one simulation can test
//! it.
//!
//! A slot is a place in a store that contains one version. Only one run of an application writes to
//! a slot. The rules therefore stay correct if a user copies the data folder or restores a backup,
//! because each run creates its own slots. They do not protect a copy of the process memory, such
//! as a virtual machine snapshot.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Identifies a slot in a store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SlotId(pub u64);

/// Identifies an object on all devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectId(pub [u8; 16]);

/// Identifies one copy of an object on one device. Another device has a different ID for the same
/// copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CopyId(pub [u8; 16]);

/// Orders the versions in one slot. It is the Unix time in seconds, or a higher number if the slot
/// was written more than once in a second. A [`Client`](crate::Client) that creates many versions
/// in one second uses earlier seconds for some of them.
///
/// Sequences from different slots are not compared, so a wrong clock does not change which versions
/// are heads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Sequence(pub u64);

/// The highest sequence in each slot, for a version and all versions it is based on.
pub type VersionMap = BTreeMap<SlotId, Sequence>;

/// What a version stores.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Content {
    /// Data from the application.
    Value(Vec<u8>),
    /// The object is deleted in this version.
    Deletion,
}

/// One saved state of an object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    /// The object that this version is a state of.
    pub object: ObjectId,
    /// The slot that contains this version.
    pub slot: SlotId,
    /// The position of this version in its slot.
    pub sequence: Sequence,
    /// This version and the versions it is based on.
    pub based_on: VersionMap,
    /// The data in this version.
    pub content: Content,
}

impl Version {
    /// Reports whether this version is `other` or is based on `other`.
    pub fn includes_version(&self, other: &Version) -> bool {
        self.object == other.object
            && self
                .based_on
                .get(&other.slot)
                .is_some_and(|sequence| *sequence >= other.sequence)
    }
}

/// The current time and a source of random bytes, which the application supplies for each operation.
pub struct Environment<'source> {
    /// The current Unix time in seconds.
    pub now: u64,
    /// Fills a buffer with random bytes. The bytes must be suitable for cryptography, because they
    /// are used for encryption nonces and identifiers.
    pub fill_random_bytes: &'source mut dyn FnMut(&mut [u8]),
}

impl Environment<'_> {
    /// Returns an array of random bytes.
    pub fn create_random_bytes<const LENGTH: usize>(&mut self) -> [u8; LENGTH] {
        let mut bytes = [0; LENGTH];
        (self.fill_random_bytes)(&mut bytes);
        bytes
    }

    fn create_slot(&mut self) -> SlotId {
        SlotId(u64::from_be_bytes(self.create_random_bytes()))
    }
}

/// The effect of a new version on the heads of a [`Replica`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadChange {
    /// The copy that the new version belongs to.
    pub copy: CopyId,
    /// The heads that the new version includes. They are not heads anymore.
    pub replaced_heads: Vec<(CopyId, Version)>,
}

/// The versions of one space that a device stores.
#[derive(Clone, Debug, Default)]
pub struct Replica {
    /// The received and written versions that no other such version is based on. An object with two
    /// heads has two copies.
    heads: BTreeMap<ObjectId, Vec<(CopyId, Version)>>,
    /// The slots that this run created, with the last sequence in each slot. Never save this field,
    /// because a copy of the saved data would then write to the same slots.
    run_slots: BTreeMap<SlotId, Sequence>,
}

impl Replica {
    /// Adds a saved head after a restart.
    pub fn restore_head(&mut self, copy: CopyId, version: Version) {
        self.insert_version(version, || copy);
    }

    /// Creates a version that is based on the versions in `based_on`.
    ///
    /// The version is not a head until the caller passes it to [`Replica::insert_version`], so that
    /// a failed encryption does not change the replica.
    pub fn prepare_version(
        &mut self,
        object: ObjectId,
        mut based_on: VersionMap,
        content: Content,
        environment: &mut Environment,
    ) -> Version {
        // The run can overwrite its slot only when the new version is based on the last version in
        // that slot. Otherwise the store would lose a version that no other version includes.
        let reusable_slot = based_on.iter().find_map(|(slot, sequence)| {
            let last = self.run_slots.get(slot)?;
            (sequence >= last).then_some((*slot, *last))
        });
        let (slot, sequence) = match reusable_slot {
            Some((slot, last)) => (slot, Sequence(environment.now.max(last.0 + 1))),
            None => (environment.create_slot(), Sequence(environment.now)),
        };
        based_on.insert(slot, sequence);
        self.run_slots.insert(slot, sequence);
        Version {
            object,
            slot,
            sequence,
            based_on,
            content,
        }
    }

    /// Adds a version. Returns `None` if a head already includes it.
    ///
    /// The version has the copy ID of a head that it replaces, or a new copy ID.
    pub fn insert_version(
        &mut self,
        version: Version,
        create_copy_id: impl FnOnce() -> CopyId,
    ) -> Option<HeadChange> {
        let heads = self.heads.entry(version.object).or_default();
        if heads
            .iter()
            .any(|(_, head)| head.includes_version(&version))
        {
            return None;
        }
        let replaced_heads: Vec<(CopyId, Version)> = heads
            .extract_if(.., |(_, head)| version.includes_version(head))
            .collect();
        let copy = replaced_heads
            .first()
            .map_or_else(create_copy_id, |(copy, _)| *copy);
        heads.push((copy, version));
        Some(HeadChange {
            copy,
            replaced_heads,
        })
    }

    /// Lists all heads. The list contains deletions.
    pub fn list_heads(&self) -> impl Iterator<Item = (CopyId, &Version)> {
        self.heads
            .values()
            .flatten()
            .map(|(copy, version)| (*copy, version))
    }

    /// Lists the heads that are not deletions.
    pub fn list_copies(&self) -> impl Iterator<Item = (CopyId, &Version)> {
        self.list_heads()
            .filter(|(_, version)| version.content != Content::Deletion)
    }

    /// Finds the version of a copy.
    pub fn find_copy(&self, copy: CopyId) -> Option<&Version> {
        self.list_copies()
            .find_map(|(candidate, version)| (candidate == copy).then_some(version))
    }

    /// Reports whether the device stores a head of an object. A deletion is a head as well.
    pub fn contains_object(&self, object: ObjectId) -> bool {
        self.heads.contains_key(&object)
    }
}

#[cfg(test)]
mod simulation;

#[cfg(test)]
mod tests {
    //! Two devices with a [`Replica`] each exchange versions of one object.

    use crate::replica::{
        Content, CopyId, Environment, HeadChange, ObjectId, Replica, Sequence, SlotId, Version,
        VersionMap,
    };

    const OBJECT: ObjectId = ObjectId([1; 16]);

    /// Calls a function with an environment that has the time `now`. Each call with another time
    /// creates other random bytes.
    fn run_at<Output>(now: u64, operation: impl FnOnce(&mut Environment) -> Output) -> Output {
        operation(&mut Environment {
            now,
            fill_random_bytes: &mut |bytes| bytes.fill(now.to_le_bytes()[0]),
        })
    }

    /// Writes a version with a value and adds it to the replica.
    fn write_value(replica: &mut Replica, based_on: VersionMap, value: u8, now: u64) -> Version {
        run_at(now, |environment| {
            let content = Content::Value(vec![value]);
            let version = replica.prepare_version(OBJECT, based_on, content, environment);
            replica.insert_version(version.clone(), || CopyId([value; 16]));
            version
        })
    }

    /// Creates the object on one device and sends it to a second device.
    fn create_shared_object() -> (Replica, Replica, Version) {
        let (mut alice, mut bob) = (Replica::default(), Replica::default());
        let shared = write_value(&mut alice, VersionMap::new(), 5, 100);
        bob.insert_version(shared.clone(), || CopyId([2; 16]));
        (alice, bob, shared)
    }

    fn list_values(replica: &Replica) -> Vec<Content> {
        replica
            .list_copies()
            .map(|(_, version)| version.content.clone())
            .collect()
    }

    /// An edit replaces the version that it is based on, and the copy keeps its ID.
    #[test]
    fn an_edit_replaces_its_base() {
        let (mut alice, mut bob, shared) = create_shared_object();
        let edit = write_value(&mut alice, shared.based_on.clone(), 6, 101);
        assert!(edit.includes_version(&shared));
        assert_eq!(
            bob.insert_version(edit, || CopyId([9; 16])),
            Some(HeadChange {
                copy: CopyId([2; 16]),
                replaced_heads: vec![(CopyId([2; 16]), shared)],
            })
        );
        assert_eq!(list_values(&bob), [Content::Value(vec![6])]);
    }

    /// The same run writes to its slot again, with a higher sequence.
    #[test]
    fn a_run_reuses_its_slot() {
        let mut replica = Replica::default();
        let first = write_value(&mut replica, VersionMap::new(), 5, 100);
        let second = write_value(&mut replica, first.based_on.clone(), 6, 100);
        assert_eq!(second.slot, first.slot);
        assert_eq!(
            (first.sequence, second.sequence),
            (Sequence(100), Sequence(101))
        );
        assert_eq!(
            second.based_on,
            VersionMap::from([(first.slot, second.sequence)])
        );
    }

    /// A restored replica does not write to the slot of an earlier run.
    #[test]
    fn a_restored_head_is_edited_in_a_new_slot() {
        let (mut alice, _, shared) = create_shared_object();
        let mut restored = Replica::default();
        let (copy, _) = alice.list_heads().next().unwrap();
        restored.restore_head(copy, shared.clone());
        assert_eq!(restored.find_copy(copy), Some(&shared));
        let edit = write_value(&mut restored, shared.based_on.clone(), 6, 101);
        assert_ne!(edit.slot, shared.slot);
        assert_eq!(edit.slot, SlotId(u64::from_be_bytes([101; 8])));
        assert_eq!(list_values(&alice), [Content::Value(vec![5])]);
        alice.insert_version(edit, || CopyId([9; 16]));
        assert_eq!(list_values(&alice), [Content::Value(vec![6])]);
    }

    /// Edits of the same version on two devices become two copies on both devices.
    #[test]
    fn concurrent_edits_become_two_copies() {
        let (mut alice, mut bob, shared) = create_shared_object();
        let from_alice = write_value(&mut alice, shared.based_on.clone(), 6, 102);
        let from_bob = write_value(&mut bob, shared.based_on.clone(), 7, 103);
        alice.insert_version(from_bob, || CopyId([9; 16]));
        bob.insert_version(from_alice, || CopyId([8; 16]));
        assert_eq!(alice.list_copies().count(), 2);
        assert_eq!(bob.list_copies().count(), 2);
        // The copy that Alice edited keeps its ID and value.
        assert_eq!(
            alice.find_copy(CopyId([5; 16])).unwrap().content,
            Content::Value(vec![6])
        );
    }

    /// A deletion on one device does not remove a concurrent edit on another device.
    #[test]
    fn an_edit_remains_after_a_concurrent_deletion() {
        let (mut alice, mut bob, shared) = create_shared_object();
        let edit = write_value(&mut alice, shared.based_on.clone(), 6, 102);
        let deletion = run_at(103, |environment| {
            let based_on = shared.based_on.clone();
            bob.prepare_version(OBJECT, based_on, Content::Deletion, environment)
        });
        bob.insert_version(deletion.clone(), || CopyId([9; 16]));
        assert!(bob.contains_object(OBJECT));
        assert_eq!(bob.list_copies().count(), 0);
        assert_eq!(bob.list_heads().count(), 1);
        alice.insert_version(deletion, || CopyId([8; 16]));
        bob.insert_version(edit, || CopyId([7; 16]));
        for device in [alice, bob] {
            assert_eq!(list_values(&device), [Content::Value(vec![6])]);
        }
    }
}
