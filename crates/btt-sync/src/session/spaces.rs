//! The trips and travellers in the open spaces of a session.
//!
//! The records in the personal spaces give access to the spaces of the trips.

use std::collections::{BTreeMap, BTreeSet};

use btt_model::{Traveller, TravellerId, TripId};
use otw::{
    ClientError, Content, CopyId, Environment, ObjectId, Sequence, SlotId, SpaceAccess, SpaceId,
    Version,
};
use otw_devices::RecordCopy;
use uuid::Uuid;

use super::{Session, SessionChange, TripEditability};
use crate::record::{DecodedTrip, PersonalRecord, TripRecord, TripRelation};

/// A trip in an open space.
pub(super) struct TripCopy {
    pub(super) space: SpaceId,
    pub(super) copy: CopyId,
    pub(super) object: ObjectId,
    /// The slot and the sequence identify the version, also after a move to another space.
    position: (SlotId, Sequence),
    /// The trip, or `None` if only a newer app can read it.
    pub(super) decoded: Option<DecodedTrip>,
}

/// A traveller in a personal space.
pub(super) struct TravellerCopy {
    pub(super) space: SpaceId,
    pub(super) copy: CopyId,
    pub(super) traveller: Traveller,
}

impl Session {
    /// Returns the space of each trip that a record gives access to, with the highest relation in
    /// these records.
    pub(super) fn list_trip_spaces(&self) -> BTreeMap<SpaceId, TripRelation> {
        let mut trip_spaces: BTreeMap<SpaceId, TripRelation> = BTreeMap::new();
        for record in self.group.list_records() {
            if let PersonalRecord::TripAccess { relation, .. } = record.record
                && let Some(space) = self.group.find_linked_space(record.copy)
            {
                let highest = trip_spaces.entry(space).or_insert(relation);
                *highest = relation.max(*highest);
            }
        }
        trip_spaces
    }

    /// Lists the records that give access to the space of a trip.
    pub(super) fn list_trip_access_records(
        &self,
        trip_space: SpaceId,
    ) -> Vec<RecordCopy<PersonalRecord>> {
        self.group
            .list_records()
            .filter(|record| self.group.find_linked_space(record.copy) == Some(trip_space))
            .collect()
    }

    /// Finds the differences between the open spaces and the last known trips and travellers, and
    /// adds them to a change.
    pub(super) fn record_content_changes(&mut self, change: &mut SessionChange) {
        let mut trips_before = std::mem::take(&mut self.trips);
        for space in self.list_trip_spaces().keys() {
            for (copy, version) in self.group.client().list_copies(*space) {
                let mut trip_id = TripId(Uuid::from_bytes(copy.0));
                if self.trips.contains_key(&trip_id) {
                    trip_id = derive_second_trip_id(copy, *space);
                }
                let position = (version.slot, version.sequence);
                let decoded = match trips_before.remove(&trip_id) {
                    Some(known) if known.position == position => known.decoded,
                    _ => {
                        let decoded = decode_trip(trip_id, version);
                        if let Some(DecodedTrip { record, .. }) = &decoded {
                            change.save_trip(record.trip.clone(), record.edited_at);
                        }
                        decoded
                    }
                };
                let trip = TripCopy {
                    space: *space,
                    copy,
                    object: version.object,
                    position,
                    decoded,
                };
                self.trips.insert(trip_id, trip);
            }
        }
        for trip_id in trips_before.into_keys() {
            change.remove_trip(trip_id);
        }

        let travellers = self.list_travellers();
        for (id, copy) in &travellers {
            if self.travellers.get(id).map(|known| &known.traveller) != Some(&copy.traveller) {
                change.save_traveller(copy.traveller.clone());
            }
        }
        for id in self.travellers.keys() {
            if !travellers.contains_key(id) {
                change.remove_traveller(*id);
            }
        }
        self.travellers = travellers;
    }

    /// Lists the travellers in the personal spaces.
    ///
    /// The object ID of a traveller is its [`TravellerId`]. If a traveller has several copies, the
    /// one with the lowest slot has this ID on each device. The other copies have their copy ID.
    fn list_travellers(&self) -> BTreeMap<TravellerId, TravellerCopy> {
        let mut records: Vec<_> = self.group.list_records().collect();
        records.sort_by_key(|record| (record.object, record.slot));
        let mut travellers = BTreeMap::new();
        for record in records {
            if let PersonalRecord::Traveller(mut traveller) = record.record {
                let mut id = TravellerId(Uuid::from_bytes(record.object.0));
                if travellers.contains_key(&id) {
                    id = TravellerId(Uuid::from_bytes(record.copy.0));
                }
                traveller.id = id;
                travellers.insert(
                    id,
                    TravellerCopy {
                        space: record.space,
                        copy: record.copy,
                        traveller,
                    },
                );
            }
        }
        travellers
    }

    /// Records the changed trips and travellers, and removes duplicate trips.
    pub(super) fn update_content(
        &mut self,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<(), ClientError> {
        self.record_content_changes(change);
        if self.remove_duplicate_trips(environment, change)? {
            self.record_content_changes(change);
        }
        Ok(())
    }

    /// Deletes a private trip of this device if another space also contains it without a
    /// difference. Returns whether it deleted a trip.
    ///
    /// A device that the user unpairs keeps its trips. If the user pairs it again, it connects
    /// them as new objects, and it also receives the objects of the other devices. If another
    /// device edits a duplicate before the deletion arrives, the edited copy stays.
    fn remove_duplicate_trips(
        &mut self,
        environment: &mut Environment,
        change: &mut SessionChange,
    ) -> Result<bool, ClientError> {
        let Some(own_space) = self.group.find_own_space() else {
            return Ok(false);
        };
        let trip_spaces = self.list_trip_spaces();
        let duplicates: BTreeSet<_> = self
            .group
            .list_records()
            .filter(|record| {
                record.space == own_space
                    && matches!(
                        record.record,
                        PersonalRecord::TripAccess {
                            relation: TripRelation::Private,
                            ..
                        }
                    )
            })
            .filter_map(|record| self.find_duplicate_trip(&record, &trip_spaces))
            .collect();
        for (space, copy) in &duplicates {
            change.heads.push(self.group.client_mut().edit_copy(
                *space,
                *copy,
                Content::Deletion,
                environment,
            )?);
        }
        Ok(!duplicates.is_empty())
    }

    /// Compares the trip of a private record with the trips in other spaces. Returns the copy to
    /// delete if two trips are the same.
    ///
    /// All devices select the same copy, because the object IDs never change. Two devices
    /// therefore cannot delete both trips at the same time.
    fn find_duplicate_trip(
        &self,
        record: &RecordCopy<PersonalRecord>,
        trip_spaces: &BTreeMap<SpaceId, TripRelation>,
    ) -> Option<(SpaceId, CopyId)> {
        let space = self.group.find_linked_space(record.copy)?;
        let (own_trips, other_trips): (Vec<_>, Vec<_>) =
            self.trips.values().partition(|trip| trip.space == space);
        own_trips.into_iter().find_map(|own| {
            let own_content = &own.decoded.as_ref()?.record;
            let other = other_trips.iter().find(|other| {
                other
                    .decoded
                    .as_ref()
                    .is_some_and(|decoded| is_same_version(&decoded.record, own_content))
            })?;
            let is_other_private = trip_spaces.get(&other.space) == Some(&TripRelation::Private);
            let duplicate = if is_other_private && own.object < other.object {
                other
            } else {
                own
            };
            Some((duplicate.space, duplicate.copy))
        })
    }

    pub(super) fn find_editability(&self, trip: &TripCopy) -> TripEditability {
        let needs_newer_app = trip
            .decoded
            .as_ref()
            .is_none_or(|decoded| decoded.needs_newer_app);
        if needs_newer_app {
            TripEditability::NeedsNewerApp
        } else if self.can_write(trip.space) {
            TripEditability::Editable
        } else {
            TripEditability::ViewOnly
        }
    }

    pub(super) fn can_write(&self, space: SpaceId) -> bool {
        matches!(
            self.group.client().find_access(space),
            Some(SpaceAccess::Editor(_))
        )
    }
}

/// Returns the ID of a trip whose copy ID is already the ID of a trip in another space.
///
/// Two spaces contain the same copy if one device shares a trip while another device unpairs a
/// device.
fn derive_second_trip_id(copy: CopyId, space: SpaceId) -> TripId {
    let mut bytes = copy.0;
    for (byte, space_byte) in bytes.iter_mut().zip(space.0) {
        *byte ^= space_byte;
    }
    TripId(Uuid::from_bytes(bytes))
}

fn decode_trip(trip_id: TripId, version: &Version) -> Option<DecodedTrip> {
    match &version.content {
        Content::Value(value) => TripRecord::decode(value, trip_id).ok(),
        Content::Deletion => None,
    }
}

/// Reports whether two trips are the same version of one trip. The IDs of the trips and their
/// authors can be different.
fn is_same_version(first: &TripRecord, second: &TripRecord) -> bool {
    if first.edited_at != second.edited_at {
        return false;
    }
    let mut trip = first.trip.clone();
    trip.id = second.trip.id;
    trip == second.trip
}
