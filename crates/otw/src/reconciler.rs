//! The comparison between a device and one store.
//!
//! Contains [`Reconciler`], which records what one store contains and lists the commands that remove
//! the difference. Each connection has its own reconciler, which starts empty. A failed upload or a
//! store that lost its data therefore needs no separate recovery, because the next connection finds
//! the same difference again.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    replica::{Sequence, SlotId, Version},
    space::{Blob, SpaceId},
    transport::{TransportCommand, TransportEvent},
};

/// How far the download of a space is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DownloadState {
    #[default]
    Running,
    Complete,
}

/// The known content of one space in the store.
#[derive(Debug, Default)]
struct StoredSpace {
    download: DownloadState,
    /// The slots in the store, with the sequence of the version in each slot.
    slots: BTreeMap<SlotId, Sequence>,
    /// The versions that this connection already sent. A refused version stays in this map, so that
    /// the reconciler sends it only once for each connection.
    sent: BTreeMap<SlotId, Sequence>,
}

/// Compares the heads of a device with the content of one store.
#[derive(Debug, Default)]
pub struct Reconciler {
    spaces: BTreeMap<SpaceId, StoredSpace>,
}

impl Reconciler {
    /// Records an event from the transport.
    ///
    /// The caller must not pass a [`TransportEvent::Received`] with a blob that it cannot open.
    /// Otherwise the reconciler assumes that the store contains a valid version.
    pub fn record_event(&mut self, event: &TransportEvent) {
        match event {
            TransportEvent::Received { space, blob } => {
                if let Some((slot, sequence)) = blob.read_position() {
                    self.record_slot(*space, slot, sequence);
                }
            }
            TransportEvent::Stored {
                space,
                slot,
                sequence,
            } => self.record_slot(*space, *slot, *sequence),
            TransportEvent::CaughtUp { space } => {
                if let Some(stored) = self.spaces.get_mut(space) {
                    stored.download = DownloadState::Complete;
                }
            }
            TransportEvent::Rejected { .. } => {}
            TransportEvent::Disconnected => self.spaces.clear(),
        }
    }

    fn record_slot(&mut self, space: SpaceId, slot: SlotId, sequence: Sequence) {
        if let Some(stored) = self.spaces.get_mut(&space) {
            let current = stored.slots.entry(slot).or_insert(sequence);
            *current = sequence.max(*current);
        }
    }

    /// Creates a subscription if the list of spaces changed.
    ///
    /// Returns `None` while a download runs, even if the list changed. A device that receives the
    /// keys of many spaces therefore subscribes to them together.
    pub fn update_subscription(&mut self, spaces: &BTreeSet<SpaceId>) -> Option<TransportCommand> {
        let is_downloading = self
            .spaces
            .values()
            .any(|stored| stored.download == DownloadState::Running);
        if is_downloading || self.spaces.keys().eq(spaces) {
            return None;
        }
        self.spaces.retain(|space, _| spaces.contains(space));
        for space in spaces {
            self.spaces.entry(*space).or_default();
        }
        Some(TransportCommand::Subscribe {
            spaces: spaces.iter().copied().collect(),
        })
    }

    /// Lists the uploads and removals for one space. `heads` contains all saved heads in the space.
    ///
    /// The list is empty until the download of the space is complete.
    pub fn list_commands<'head>(
        &mut self,
        space: SpaceId,
        heads: impl Iterator<Item = (&'head Version, &'head Blob)>,
    ) -> Vec<TransportCommand> {
        let mut commands = Vec::new();
        let Some(stored) = self
            .spaces
            .get_mut(&space)
            .filter(|stored| stored.download == DownloadState::Complete)
        else {
            return commands;
        };
        for (version, blob) in heads {
            let (slot, sequence) = (version.slot, version.sequence);
            match stored.slots.get(&slot) {
                // The store confirmed this head, so a slot is not needed anymore if the head
                // includes its version.
                Some(stored_sequence) if *stored_sequence == sequence => {
                    for (old_slot, included) in &version.based_on {
                        let is_included = *old_slot != slot
                            && stored
                                .slots
                                .get(old_slot)
                                .is_some_and(|old_sequence| old_sequence <= included);
                        if is_included && let Some(sequence) = stored.slots.remove(old_slot) {
                            commands.push(TransportCommand::Remove {
                                space,
                                slot: *old_slot,
                                sequence,
                            });
                        }
                    }
                }
                Some(stored_sequence) if *stored_sequence > sequence => {}
                _ => {
                    if stored.sent.get(&slot) != Some(&sequence) {
                        stored.sent.insert(slot, sequence);
                        commands.push(TransportCommand::Publish {
                            space,
                            slot,
                            sequence,
                            blob: blob.clone(),
                        });
                    }
                }
            }
        }
        commands
    }

    /// Reports whether the download of a space is complete and the store confirmed each of the
    /// heads.
    pub fn has_stored_heads<'head>(
        &self,
        space: SpaceId,
        mut heads: impl Iterator<Item = &'head Version>,
    ) -> bool {
        self.spaces.get(&space).is_some_and(|stored| {
            stored.download == DownloadState::Complete
                && heads.all(|version| stored.slots.get(&version.slot) == Some(&version.sequence))
        })
    }
}

#[cfg(test)]
mod tests {
    //! A [`Reconciler`] compares fixed heads with the events of one store.

    use std::collections::BTreeSet;

    use crate::reconciler::Reconciler;
    use crate::replica::{Content, ObjectId, Sequence, SlotId, Version, VersionMap};
    use crate::space::{Blob, SpaceId};
    use crate::transport::{TransportCommand, TransportEvent};

    const SPACE: SpaceId = SpaceId([1; 32]);

    /// Creates a head in `slot` that is based on the versions in `based_on`.
    fn create_head(slot: u64, sequence: u64, based_on: &[(u64, u64)]) -> (Version, Blob) {
        let mut versions: VersionMap = based_on
            .iter()
            .map(|(slot, sequence)| (SlotId(*slot), Sequence(*sequence)))
            .collect();
        versions.insert(SlotId(slot), Sequence(sequence));
        let version = Version {
            object: ObjectId([2; 16]),
            slot: SlotId(slot),
            sequence: Sequence(sequence),
            based_on: versions,
            content: Content::Deletion,
        };
        (version, Blob(vec![3]))
    }

    fn list_commands(reconciler: &mut Reconciler, head: &(Version, Blob)) -> Vec<TransportCommand> {
        reconciler.list_commands(SPACE, std::iter::once((&head.0, &head.1)))
    }

    /// Creates a reconciler with a complete download of an empty store.
    fn connect() -> Reconciler {
        let mut reconciler = Reconciler::default();
        let spaces = BTreeSet::from([SPACE]);
        assert_eq!(
            reconciler.update_subscription(&spaces),
            Some(TransportCommand::Subscribe {
                spaces: vec![SPACE]
            })
        );
        assert_eq!(reconciler.update_subscription(&spaces), None);
        reconciler.record_event(&TransportEvent::CaughtUp { space: SPACE });
        reconciler
    }

    fn confirm(reconciler: &mut Reconciler, head: &(Version, Blob)) {
        reconciler.record_event(&TransportEvent::Stored {
            space: SPACE,
            slot: head.0.slot,
            sequence: head.0.sequence,
        });
    }

    /// Nothing is uploaded before the store reported its content.
    #[test]
    fn a_head_is_sent_once_after_the_download() {
        let head = create_head(4, 10, &[]);
        let mut reconciler = Reconciler::default();
        reconciler.update_subscription(&BTreeSet::from([SPACE]));
        assert_eq!(list_commands(&mut reconciler, &head), []);

        let mut reconciler = connect();
        let commands = list_commands(&mut reconciler, &head);
        assert!(matches!(commands[..], [TransportCommand::Publish { .. }]));
        assert_eq!(list_commands(&mut reconciler, &head), []);
        assert!(!reconciler.has_stored_heads(SPACE, std::iter::once(&head.0)));
        confirm(&mut reconciler, &head);
        assert!(reconciler.has_stored_heads(SPACE, std::iter::once(&head.0)));
    }

    /// A slot is removed only after the store confirmed a head that includes its version.
    #[test]
    fn an_included_slot_is_removed() {
        let old = create_head(4, 10, &[]);
        let new = create_head(5, 11, &[(4, 10)]);
        let mut reconciler = connect();
        list_commands(&mut reconciler, &old);
        confirm(&mut reconciler, &old);
        let commands = list_commands(&mut reconciler, &new);
        assert!(matches!(commands[..], [TransportCommand::Publish { .. }]));
        confirm(&mut reconciler, &new);
        assert_eq!(
            list_commands(&mut reconciler, &new),
            [TransportCommand::Remove {
                space: SPACE,
                slot: SlotId(4),
                sequence: Sequence(10),
            }]
        );
    }
}
