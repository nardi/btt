//! The trips and travellers of the traveller, kept in memory and handed to the page as JSON.

use btt_model::{
    CURRENT_TRIP_SCHEMA_VERSION, StoredTrip, Traveller, Trip, TripId, TripSummary,
    trip_from_document_value,
};
use btt_sync::{SavedHead, SavedTrip, SessionChange, SynchronizationSettings};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// A trip with the moment it last changed.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct TripEntry {
    /// The trip and the schema version it was written with.
    #[serde(deserialize_with = "read_trip_document")]
    stored: StoredTrip,
    /// When the trip last changed, in milliseconds since the Unix epoch.
    updated_at: u64,
}

/// Reads a trip of any known schema version and upgrades it to the current one.
fn read_trip_document<'de, D: Deserializer<'de>>(deserializer: D) -> Result<StoredTrip, D::Error> {
    let document = Value::deserialize(deserializer)?;
    let trip = trip_from_document_value(document).map_err(serde::de::Error::custom)?;
    Ok(StoredTrip {
        schema_version: CURRENT_TRIP_SCHEMA_VERSION,
        trip,
    })
}

/// What the page keeps between visits.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct WebStorage {
    /// Every trip.
    trips: Vec<TripEntry>,
    /// Every traveller profile.
    travellers: Vec<Traveller>,
    /// Whether the app checks for a newer timetable on startup. A missing value means yes.
    #[serde(default = "default_checks_enabled")]
    pub(crate) timetable_checks_enabled: bool,
    /// The settings of the synchronization session.
    #[serde(default)]
    pub(crate) synchronization: SynchronizationSettings,
    /// The heads of all synchronized objects.
    #[serde(default)]
    pub(crate) heads: Vec<SavedHead>,
}

/// The check for a newer timetable is on until the traveller turns it off.
fn default_checks_enabled() -> bool {
    true
}

impl WebStorage {
    /// Reads the state that `to_json` wrote.
    pub(crate) fn from_json(json: &str) -> Result<Self, String> {
        serde_json::from_str(json)
            .map_err(|error| format!("the stored state is unreadable: {error}"))
    }

    /// Writes the whole state as JSON.
    pub(crate) fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Returns a summary of every trip, most recently changed first.
    pub(crate) fn list_trips(&self) -> Vec<TripSummary> {
        let mut entries: Vec<&TripEntry> = self.trips.iter().collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.updated_at));
        entries
            .into_iter()
            .map(|entry| {
                let trip = &entry.stored.trip;
                TripSummary {
                    trip_id: trip.id,
                    name: trip.name.clone(),
                    start_date: trip.start_date,
                    place_count: u16::try_from(trip.itinerary.trip_places().count())
                        .unwrap_or(u16::MAX),
                    route: trip.summary_route(),
                }
            })
            .collect()
    }

    /// Returns a trip.
    pub(crate) fn load_trip(&self, trip_id: TripId) -> Option<Trip> {
        self.trips
            .iter()
            .find(|entry| entry.stored.trip.id == trip_id)
            .map(|entry| entry.stored.trip.clone())
    }

    /// Saves everything in a change of the synchronization session.
    ///
    /// All changes of trips and travellers use this function, also without synchronization.
    pub(crate) fn apply_change(&mut self, change: &SessionChange) {
        if let Some(settings) = &change.settings {
            self.synchronization = settings.clone();
        }
        for storage_change in &change.heads {
            let head = &storage_change.head;
            let slot = head.version.slot;
            self.heads.retain(|saved| {
                saved.space != storage_change.space
                    || (saved.slot != slot && !storage_change.replaced_slots.contains(&saved.slot))
            });
            self.heads.push(SavedHead {
                space: storage_change.space,
                slot,
                copy: head.copy,
                blob: head.blob.clone(),
            });
        }
        self.heads
            .retain(|saved| !change.closed_spaces.contains(&saved.space));
        for saved in &change.saved_trips {
            self.save_trip(saved);
        }
        self.trips
            .retain(|entry| !change.removed_trips.contains(&entry.stored.trip.id));
        for traveller in &change.saved_travellers {
            self.save_traveller(traveller);
        }
        self.travellers
            .retain(|traveller| !change.removed_travellers.contains(&traveller.id));
    }

    /// Inserts a trip, or replaces the one with the same ID.
    fn save_trip(&mut self, saved: &SavedTrip) {
        let new_entry = TripEntry {
            stored: StoredTrip {
                schema_version: CURRENT_TRIP_SCHEMA_VERSION,
                trip: saved.trip.clone(),
            },
            updated_at: saved.edited_at * 1000,
        };
        match self
            .trips
            .iter_mut()
            .find(|entry| entry.stored.trip.id == saved.trip.id)
        {
            Some(entry) => *entry = new_entry,
            None => self.trips.push(new_entry),
        }
    }

    /// Returns every trip with the time of its last change.
    pub(crate) fn list_saved_trips(&self) -> Vec<SavedTrip> {
        self.trips
            .iter()
            .map(|entry| SavedTrip {
                trip: entry.stored.trip.clone(),
                edited_at: entry.updated_at / 1000,
            })
            .collect()
    }

    /// Returns every traveller profile.
    pub(crate) fn travellers(&self) -> &[Traveller] {
        &self.travellers
    }

    /// Inserts a traveller profile, or replaces the one with the same ID.
    fn save_traveller(&mut self, traveller: &Traveller) {
        match self
            .travellers
            .iter_mut()
            .find(|existing| existing.id == traveller.id)
        {
            Some(existing) => *existing = traveller.clone(),
            None => self.travellers.push(traveller.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use btt_sync::{DeviceContent, Environment, Session};
    use serde_json::json;

    use super::*;

    #[test]
    fn a_trip_from_an_old_version_is_migrated() {
        let document: Value =
            serde_json::from_str(include_str!("../../btt-model/tests/fixtures/trip_v1.json"))
                .unwrap();
        let state = json!({
            "trips": [{ "stored": document, "updated_at": 5000 }],
            "travellers": [],
        });
        let storage = WebStorage::from_json(&state.to_string()).unwrap();
        assert_eq!(storage.list_trips().len(), 1);
        assert_eq!(
            storage.trips[0].stored.schema_version,
            CURRENT_TRIP_SCHEMA_VERSION
        );
    }

    #[test]
    fn a_session_continues_from_the_saved_state() {
        let mut storage = WebStorage::default();
        let mut session = Session::default();
        let mut next_byte = 0;
        let mut fill_random_bytes = |bytes: &mut [u8]| {
            for byte in bytes {
                next_byte = u8::wrapping_add(next_byte, 1);
                *byte = next_byte;
            }
        };
        let mut environment = Environment {
            now: 5,
            fill_random_bytes: &mut fill_random_bytes,
        };
        let mut trip = Trip::new("Rome".into(), chrono::NaiveDate::default());
        let change = session.save_trip(trip.clone(), &mut environment).unwrap();
        storage.apply_change(&change);
        let change = session
            .synchronize_everything(
                &DeviceContent {
                    name: "Laptop",
                    trips: &storage.list_saved_trips(),
                    travellers: &[],
                },
                &mut environment,
            )
            .unwrap();
        storage.apply_change(&change);
        trip.name = "Naples".into();
        let change = session.save_trip(trip.clone(), &mut environment).unwrap();
        storage.apply_change(&change);

        let storage = WebStorage::from_json(&storage.to_json()).unwrap();
        // The heads are the trip, its keys in the personal space and the name of the device.
        assert_eq!(storage.heads.len(), 3);
        let session = Session::restore(storage.synchronization.clone(), storage.heads.clone());
        assert_eq!(
            session.list_restored_objects().saved_trips,
            [SavedTrip { trip, edited_at: 5 }]
        );
    }
}
