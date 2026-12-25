//! The messages between `otw` and a transport.
//!
//! A transport connects to one store. It can deliver a blob late, more than once or in any order. A
//! store can lose a blob, but it must not replace a blob with one that has a lower sequence. `otw`
//! has no other requirements for a transport.

use crate::{
    replica::{Sequence, SlotId},
    space::{Blob, SpaceId},
};

/// A request from `otw` to a transport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportCommand {
    /// Download all blobs in these spaces and report later changes. Replaces the previous list.
    Subscribe {
        /// All spaces that the application opened.
        spaces: Vec<SpaceId>,
    },
    /// Store a blob, unless the slot has the same or a higher sequence.
    Publish {
        /// The space that the blob belongs to.
        space: SpaceId,
        /// The slot that the blob replaces.
        slot: SlotId,
        /// The sequence of the version in the blob.
        sequence: Sequence,
        /// The encrypted version.
        blob: Blob,
    },
    /// Remove a blob from the store. A transport can ignore this command.
    Remove {
        /// The space that the blob belongs to.
        space: SpaceId,
        /// The slot that contains the blob.
        slot: SlotId,
        /// The sequence of the version in the blob.
        sequence: Sequence,
    },
}

/// A report from a transport to `otw`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportEvent {
    /// The store contains this blob.
    Received {
        /// The space that the blob belongs to.
        space: SpaceId,
        /// The encrypted version.
        blob: Blob,
    },
    /// The download that the last [`TransportCommand::Subscribe`] started is complete for this
    /// space.
    CaughtUp {
        /// The space with a complete download.
        space: SpaceId,
    },
    /// The store saved a blob after a [`TransportCommand::Publish`].
    Stored {
        /// The space that the blob belongs to.
        space: SpaceId,
        /// The slot that contains the blob.
        slot: SlotId,
        /// The sequence of the version in the blob.
        sequence: Sequence,
    },
    /// The store refused a blob after a [`TransportCommand::Publish`].
    Rejected {
        /// The space that the blob belongs to.
        space: SpaceId,
        /// The slot in the refused command.
        slot: SlotId,
        /// The sequence in the refused command.
        sequence: Sequence,
        /// The explanation from the store.
        reason: String,
    },
    /// The connection is closed. The transport does not send more events.
    Disconnected,
}

#[cfg(test)]
mod tests {
    //! A transport performs each [`TransportCommand`] and answers with a [`TransportEvent`].

    use crate::memory_store::MemoryStore;
    use crate::replica::{Sequence, SlotId};
    use crate::space::{Blob, SpaceId};
    use crate::transport::{TransportCommand, TransportEvent};

    /// A store confirms a published blob, and a subscription delivers it.
    #[test]
    fn a_published_blob_arrives_through_a_subscription() {
        let mut store = MemoryStore::default();
        let (space, slot, sequence) = (SpaceId([1; 32]), SlotId(2), Sequence(3));
        let blob = Blob(vec![4]);
        assert_eq!(
            store.perform_command(TransportCommand::Publish {
                space,
                slot,
                sequence,
                blob: blob.clone(),
            }),
            [TransportEvent::Stored {
                space,
                slot,
                sequence,
            }]
        );
        assert_eq!(
            store.perform_command(TransportCommand::Subscribe {
                spaces: vec![space],
            }),
            [
                TransportEvent::Received { space, blob },
                TransportEvent::CaughtUp { space },
            ]
        );
    }
}
