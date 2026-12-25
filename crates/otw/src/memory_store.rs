//! A store in memory, for tests.
//!
//! Contains [`MemoryStore`], which follows the same rules as a real store: a slot contains the blob
//! with the highest sequence. The crates that use `otw` can test their own code with it, without a
//! network.

use std::collections::BTreeMap;

use crate::{
    replica::{Sequence, SlotId},
    space::{Blob, SpaceId},
    transport::{TransportCommand, TransportEvent},
};

/// The blobs in a store that has no network connection.
#[derive(Clone, Debug, Default)]
pub struct MemoryStore {
    blobs: BTreeMap<(SpaceId, SlotId), (Sequence, Blob)>,
}

impl MemoryStore {
    /// Performs a command and returns the answers of the store.
    ///
    /// The store does not send a new blob to other devices. A test calls
    /// [`MemoryStore::list_blobs`] for that.
    pub fn perform_command(&mut self, command: TransportCommand) -> Vec<TransportEvent> {
        match command {
            TransportCommand::Subscribe { spaces } => {
                let mut events = self.list_blobs(&spaces);
                events.extend(
                    spaces
                        .into_iter()
                        .map(|space| TransportEvent::CaughtUp { space }),
                );
                events
            }
            TransportCommand::Publish {
                space,
                slot,
                sequence,
                blob,
            } => {
                let current = self
                    .blobs
                    .entry((space, slot))
                    .or_insert_with(|| (sequence, blob.clone()));
                if current.0 < sequence {
                    *current = (sequence, blob);
                }
                vec![TransportEvent::Stored {
                    space,
                    slot,
                    sequence,
                }]
            }
            TransportCommand::Remove {
                space,
                slot,
                sequence,
            } => {
                self.blobs.retain(|key, (stored_sequence, _)| {
                    *key != (space, slot) || *stored_sequence > sequence
                });
                Vec::new()
            }
        }
    }

    /// Lists the blobs in these spaces.
    pub fn list_blobs(&self, spaces: &[SpaceId]) -> Vec<TransportEvent> {
        self.blobs
            .iter()
            .filter(|((space, _), _)| spaces.contains(space))
            .map(|((space, _), (_, blob))| TransportEvent::Received {
                space: *space,
                blob: blob.clone(),
            })
            .collect()
    }

    /// Counts the blobs in all spaces.
    pub fn count_blobs(&self) -> usize {
        self.blobs.len()
    }
}

#[cfg(test)]
mod tests {
    //! Commands with fixed blobs fill a [`MemoryStore`].

    use crate::memory_store::MemoryStore;
    use crate::replica::{Sequence, SlotId};
    use crate::space::{Blob, SpaceId};
    use crate::transport::{TransportCommand, TransportEvent};

    const SPACE: SpaceId = SpaceId([1; 32]);

    fn publish(store: &mut MemoryStore, sequence: u64, byte: u8) {
        store.perform_command(TransportCommand::Publish {
            space: SPACE,
            slot: SlotId(2),
            sequence: Sequence(sequence),
            blob: Blob(vec![byte]),
        });
    }

    fn remove(store: &mut MemoryStore, sequence: u64) {
        store.perform_command(TransportCommand::Remove {
            space: SPACE,
            slot: SlotId(2),
            sequence: Sequence(sequence),
        });
    }

    fn received(byte: u8) -> TransportEvent {
        TransportEvent::Received {
            space: SPACE,
            blob: Blob(vec![byte]),
        }
    }

    /// A slot keeps the blob with the highest sequence.
    #[test]
    fn a_lower_sequence_does_not_replace_a_blob() {
        let mut store = MemoryStore::default();
        publish(&mut store, 5, 1);
        publish(&mut store, 4, 2);
        assert_eq!(store.list_blobs(&[SPACE]), [received(1)]);
        publish(&mut store, 6, 3);
        assert_eq!(store.list_blobs(&[SPACE]), [received(3)]);
        assert_eq!(store.list_blobs(&[]), []);
    }

    /// A removal for an older version has no effect.
    #[test]
    fn a_removal_does_not_remove_a_newer_blob() {
        let mut store = MemoryStore::default();
        publish(&mut store, 5, 1);
        remove(&mut store, 4);
        assert_eq!(store.count_blobs(), 1);
        remove(&mut store, 5);
        assert_eq!(store.count_blobs(), 0);
    }
}
