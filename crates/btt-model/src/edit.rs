//! Edits the frontend sends to change a trip, and the rules that apply them.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use smol_str::SmolStr;
use specta::Type;
use thiserror::Error;

use crate::coordinates::GeoCoordinates;
use crate::history::TripHistoryState;
use crate::itinerary::{
    Itinerary, ItineraryRoute, LegTravelMode, PlaceStay, PlaceWindowOverride, StationSearchRadius,
    TripPlace, TripPlaceId, ViaPlace,
};
use crate::plan::JourneyChoice;
use crate::time::DurationMinutes;
use crate::trip::{ChosenJourney, LegTransferOverride, Trip, TripPreferences};

/// One change to a trip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum TripEdit {
    /// Changes the trip's name.
    RenameTrip(SmolStr),
    /// Changes the date of the first departure.
    SetStartDate(NaiveDate),
    /// Adds a place.
    AddPlace {
        /// The place to add.
        place: NewTripPlace,
        /// Where the place goes.
        insert_at: PlaceInsertionPoint,
    },
    /// Moves a place to new coordinates.
    MovePlace {
        /// The place to move.
        place_id: TripPlaceId,
        /// The new coordinates.
        coordinates: GeoCoordinates,
    },
    /// Changes the name of a place.
    RenamePlace {
        /// The place to rename.
        place_id: TripPlaceId,
        /// The new name.
        name: SmolStr,
    },
    /// Changes how far from a place the planner may look for stations.
    SetStationSearchRadius {
        /// The place to change.
        place_id: TripPlaceId,
        /// The new radius.
        radius: StationSearchRadius,
    },
    /// Sets or clears the time windows that replace the trip's defaults at a place.
    SetPlaceWindowOverride {
        /// The place to change.
        place_id: TripPlaceId,
        /// The new override, or `None` to use the trip's defaults.
        window_override: Option<PlaceWindowOverride>,
    },
    /// Removes a place.
    RemovePlace(TripPlaceId),
    /// Moves a place to another position in the itinerary.
    ReorderPlace {
        /// The place to move.
        place_id: TripPlaceId,
        /// Index of the place after the move.
        new_index: u16,
    },
    /// Changes how long the traveller stays at a via place.
    SetPlaceStay {
        /// The via place to change.
        place_id: TripPlaceId,
        /// The new stay.
        stay: PlaceStay,
    },
    /// Changes whether the leg that arrives at a place includes a night train.
    SetLegTravelMode {
        /// Place at which the leg arrives. Every place except the origin has one arriving leg.
        arrival_place_id: TripPlaceId,
        /// The new travel mode.
        travel_mode: LegTravelMode,
    },
    /// Replaces the trip-wide preferences.
    SetTripPreferences(TripPreferences),
    /// Picks a journey for the leg that arrives at a place, or goes back to the planner's pick.
    ChooseJourney {
        /// Place at which the leg arrives.
        arrival_place_id: TripPlaceId,
        /// The picked journey, or `None` for the planner's pick. Boxed, because a choice holds
        /// several train labels and would make every edit as large.
        choice: Option<Box<JourneyChoice>>,
    },
    /// Sets the minimum transfer time of the leg that arrives at a place, or goes back to the
    /// trip-wide time.
    SetLegMinimumTransferTime {
        /// Place at which the leg arrives.
        arrival_place_id: TripPlaceId,
        /// The leg's own minimum transfer time, or `None` for the trip-wide time.
        minimum_transfer_time: Option<DurationMinutes>,
    },
}

impl TripEdit {
    /// Describes the edit in a few words for the undo and redo buttons, such as "Move Berlin".
    /// `trip` is the trip before the edit, which still has the names of the places it touches.
    pub fn describe(&self, trip: &Trip) -> SmolStr {
        let place_name = |place_id: &TripPlaceId| {
            trip.itinerary
                .place(*place_id)
                .map_or_else(|| SmolStr::new("a place"), |place| place.name.clone())
        };
        let text = match self {
            Self::RenameTrip(_) => "Rename the trip".to_owned(),
            Self::SetStartDate(_) => "Change the start date".to_owned(),
            Self::AddPlace { place, .. } => format!("Add {}", place.name),
            Self::MovePlace { place_id, .. } => format!("Move {}", place_name(place_id)),
            Self::RenamePlace { place_id, name } => {
                format!("Rename {} to {name}", place_name(place_id))
            }
            Self::SetStationSearchRadius { place_id, .. } => {
                format!("Change the station radius of {}", place_name(place_id))
            }
            Self::SetPlaceWindowOverride {
                place_id,
                window_override: Some(_),
            } => format!("Change the times of {}", place_name(place_id)),
            Self::SetPlaceWindowOverride {
                place_id,
                window_override: None,
            } => format!("Use the default times at {}", place_name(place_id)),
            Self::RemovePlace(place_id) => format!("Remove {}", place_name(place_id)),
            Self::ReorderPlace { place_id, .. } => format!("Reorder {}", place_name(place_id)),
            Self::SetPlaceStay {
                place_id,
                stay: PlaceStay::Nights(nights),
            } => {
                let unit = if nights.get() == 1 { "night" } else { "nights" };
                format!("Stay {nights} {unit} in {}", place_name(place_id))
            }
            Self::SetPlaceStay { place_id, .. } => {
                format!("Visit {} on the same day", place_name(place_id))
            }
            Self::SetLegTravelMode {
                arrival_place_id,
                travel_mode: LegTravelMode::Overnight(_),
            } => format!("Take a night train to {}", place_name(arrival_place_id)),
            Self::SetLegTravelMode {
                arrival_place_id, ..
            } => format!("Travel to {} by day", place_name(arrival_place_id)),
            Self::SetTripPreferences(_) => "Change the preferences".to_owned(),
            Self::ChooseJourney {
                arrival_place_id,
                choice: Some(_),
            } => format!("Pick a journey to {}", place_name(arrival_place_id)),
            Self::ChooseJourney {
                arrival_place_id,
                choice: None,
            } => format!(
                "Use the planner's journey to {}",
                place_name(arrival_place_id)
            ),
            Self::SetLegMinimumTransferTime {
                arrival_place_id,
                minimum_transfer_time: Some(_),
            } => format!(
                "Change the transfer time to {}",
                place_name(arrival_place_id)
            ),
            Self::SetLegMinimumTransferTime {
                arrival_place_id,
                minimum_transfer_time: None,
            } => format!(
                "Use the default transfer time to {}",
                place_name(arrival_place_id)
            ),
        };
        SmolStr::new(text)
    }
}

/// Applies one edit. On error the trip stays unchanged.
///
/// # Errors
///
/// Returns an error when the edit names a place the trip does not have, asks for something
/// the place's position does not allow, or would exceed the place limit.
pub fn apply_edit(trip: &mut Trip, edit: TripEdit) -> Result<TripEditNotices, TripEditError> {
    let notices = apply_edit_to_parts(trip, edit)?;
    drop_choices_of_missing_legs(trip);
    Ok(notices)
}

/// Something an edit changed besides what it asked for, shown to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum TripEditNotice {
    /// Two places with an overnight leg between them are no longer adjacent, so the overnight
    /// options of that leg were dropped.
    OvernightOptionDropped {
        /// Place the dropped leg left from.
        departure_place_id: TripPlaceId,
        /// Place the dropped leg arrived at.
        arrival_place_id: TripPlaceId,
    },
}

/// Notices of one edit. Most edits have none.
pub type TripEditNotices = SmallVec<[TripEditNotice; 2]>;

/// Reasons an edit can be rejected. A rejected edit leaves the trip unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error, Serialize, Deserialize, Type)]
pub enum TripEditError {
    /// The trip has no place with this ID.
    #[error("the trip has no place with ID {0:?}")]
    UnknownPlace(TripPlaceId),
    /// Only via places have a stay. The origin and the destination do not.
    #[error("place {0:?} is the origin or the destination, which have no stay")]
    PlaceHasNoStay(TripPlaceId),
    /// The origin has no leg that arrives at it.
    #[error("place {0:?} is the origin, which has no arriving leg")]
    PlaceHasNoArrivingLeg(TripPlaceId),
    /// The index is past the end of the itinerary.
    #[error("index {index} is past the end of an itinerary with {place_count} places")]
    IndexOutOfRange {
        /// The rejected index.
        index: u16,
        /// Number of places in the itinerary.
        place_count: u16,
    },
    /// The itinerary already has the largest number of places allowed.
    #[error("an itinerary can have at most {MAXIMUM_PLACE_COUNT} places")]
    TooManyPlaces,
}

/// The trip after an edit, with the notices the edit produced and the state of the undo
/// history. Undo and redo return it too, with no notices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct TripEditOutcome {
    /// The trip after the edit.
    pub trip: Trip,
    /// Side effects of the edit, shown to the user.
    #[specta(type = Vec<TripEditNotice>)]
    pub notices: TripEditNotices,
    /// What undo and redo would do after the edit.
    pub history: TripHistoryState,
}

/// A place to add to a trip. The trip assigns its ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct NewTripPlace {
    /// Name shown in the itinerary.
    pub name: SmolStr,
    /// Point the traveller travels to or from.
    pub coordinates: GeoCoordinates,
    /// Largest distance to a station the planner may use for this place.
    pub station_search_radius: StationSearchRadius,
}

/// Where a new place goes in the itinerary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum PlaceInsertionPoint {
    /// Before the place at this index, or at the end when the index equals the place count.
    AtIndex(u16),
    /// The position that adds the least straight-line distance to the itinerary, including a new
    /// origin before the first place or a new destination after the last.
    LeastAddedDistance,
}

/// Largest number of places in one itinerary.
pub(crate) const MAXIMUM_PLACE_COUNT: usize = 255;

/// Applies one edit to the part of the trip it changes.
fn apply_edit_to_parts(trip: &mut Trip, edit: TripEdit) -> Result<TripEditNotices, TripEditError> {
    match edit {
        TripEdit::RenameTrip(name) => {
            trip.name = name;
            Ok(TripEditNotices::new())
        }
        TripEdit::SetStartDate(start_date) => {
            trip.start_date = start_date;
            Ok(TripEditNotices::new())
        }
        TripEdit::SetTripPreferences(preferences) => {
            trip.preferences = preferences;
            Ok(TripEditNotices::new())
        }
        TripEdit::AddPlace { place, insert_at } => add_place(trip, place, insert_at),
        TripEdit::MovePlace {
            place_id,
            coordinates,
        } => update_place(trip, place_id, |place| place.coordinates = coordinates),
        TripEdit::RenamePlace { place_id, name } => {
            update_place(trip, place_id, |place| place.name = name)
        }
        TripEdit::SetStationSearchRadius { place_id, radius } => {
            update_place(trip, place_id, |place| place.station_search_radius = radius)
        }
        TripEdit::SetPlaceWindowOverride {
            place_id,
            window_override,
        } => update_place(trip, place_id, |place| {
            place.window_override = window_override;
        }),
        TripEdit::RemovePlace(place_id) => {
            let mut layout = ItineraryLayout::from_itinerary(&trip.itinerary);
            let index = layout.index_of(place_id)?;
            layout.places.remove(index);
            Ok(replace_itinerary(trip, &layout))
        }
        TripEdit::ReorderPlace {
            place_id,
            new_index,
        } => {
            let mut layout = ItineraryLayout::from_itinerary(&trip.itinerary);
            let index = layout.index_of(place_id)?;
            let place = layout.places.remove(index);
            if usize::from(new_index) > layout.places.len() {
                return Err(TripEditError::IndexOutOfRange {
                    index: new_index,
                    place_count: layout.place_count(),
                });
            }
            layout.places.insert(usize::from(new_index), place);
            Ok(replace_itinerary(trip, &layout))
        }
        TripEdit::SetPlaceStay { place_id, stay } => {
            let mut layout = ItineraryLayout::from_itinerary(&trip.itinerary);
            let index = layout.index_of(place_id)?;
            if index == 0 || index + 1 == layout.places.len() {
                return Err(TripEditError::PlaceHasNoStay(place_id));
            }
            set_entry(&mut layout.stays, place_id, stay);
            Ok(replace_itinerary(trip, &layout))
        }
        TripEdit::SetLegTravelMode {
            arrival_place_id,
            travel_mode,
        } => {
            let mut layout = ItineraryLayout::from_itinerary(&trip.itinerary);
            let index = layout.index_of(arrival_place_id)?;
            let Some(previous_index) = index.checked_sub(1) else {
                return Err(TripEditError::PlaceHasNoArrivingLeg(arrival_place_id));
            };
            let leg_key = (layout.places[previous_index].id, arrival_place_id);
            set_entry(&mut layout.leg_travel_modes, leg_key, travel_mode);
            Ok(replace_itinerary(trip, &layout))
        }
        TripEdit::ChooseJourney {
            arrival_place_id,
            choice,
        } => choose_journey(trip, arrival_place_id, choice),
        TripEdit::SetLegMinimumTransferTime {
            arrival_place_id,
            minimum_transfer_time,
        } => set_leg_minimum_transfer_time(trip, arrival_place_id, minimum_transfer_time),
    }
}

/// Returns the place that the leg arriving at `arrival_place_id` departs from.
fn departure_place_id_of_leg(
    trip: &Trip,
    arrival_place_id: TripPlaceId,
) -> Result<TripPlaceId, TripEditError> {
    let layout = ItineraryLayout::from_itinerary(&trip.itinerary);
    let index = layout.index_of(arrival_place_id)?;
    let Some(previous_index) = index.checked_sub(1) else {
        return Err(TripEditError::PlaceHasNoArrivingLeg(arrival_place_id));
    };
    Ok(layout.places[previous_index].id)
}

/// Replaces the chosen journey of a leg, or removes it when `choice` is `None`.
fn choose_journey(
    trip: &mut Trip,
    arrival_place_id: TripPlaceId,
    choice: Option<Box<JourneyChoice>>,
) -> Result<TripEditNotices, TripEditError> {
    let departure_place_id = departure_place_id_of_leg(trip, arrival_place_id)?;
    trip.chosen_journeys
        .retain(|chosen| chosen.arrival_place_id != arrival_place_id);
    if let Some(choice) = choice {
        trip.chosen_journeys.push(ChosenJourney {
            departure_place_id,
            arrival_place_id,
            choice: *choice,
        });
    }
    Ok(TripEditNotices::new())
}

/// Replaces the minimum transfer time of a leg, or removes it when it is `None`.
fn set_leg_minimum_transfer_time(
    trip: &mut Trip,
    arrival_place_id: TripPlaceId,
    minimum_transfer_time: Option<DurationMinutes>,
) -> Result<TripEditNotices, TripEditError> {
    let departure_place_id = departure_place_id_of_leg(trip, arrival_place_id)?;
    trip.leg_transfer_overrides
        .retain(|leg| leg.arrival_place_id != arrival_place_id);
    if let Some(minimum_transfer_time) = minimum_transfer_time {
        trip.leg_transfer_overrides.push(LegTransferOverride {
            departure_place_id,
            arrival_place_id,
            minimum_transfer_time,
        });
    }
    Ok(TripEditNotices::new())
}

/// Drops the journey choices and transfer time overrides of legs that no longer exist, such
/// as after a reorder that separated their two places.
pub(crate) fn drop_choices_of_missing_legs(trip: &mut Trip) {
    let legs: SmallVec<[(TripPlaceId, TripPlaceId); 16]> = trip
        .itinerary
        .legs()
        .map(|leg| (leg.departure_place.id, leg.arrival_place.id))
        .collect();
    trip.chosen_journeys
        .retain(|chosen| legs.contains(&(chosen.departure_place_id, chosen.arrival_place_id)));
    trip.leg_transfer_overrides
        .retain(|leg| legs.contains(&(leg.departure_place_id, leg.arrival_place_id)));
}

/// Adds a place at the requested position and assigns it the next free ID.
fn add_place(
    trip: &mut Trip,
    new_place: NewTripPlace,
    insert_at: PlaceInsertionPoint,
) -> Result<TripEditNotices, TripEditError> {
    let mut layout = ItineraryLayout::from_itinerary(&trip.itinerary);
    if layout.places.len() >= MAXIMUM_PLACE_COUNT {
        return Err(TripEditError::TooManyPlaces);
    }
    let index = match insert_at {
        PlaceInsertionPoint::AtIndex(index) if usize::from(index) <= layout.places.len() => {
            usize::from(index)
        }
        PlaceInsertionPoint::AtIndex(index) => {
            return Err(TripEditError::IndexOutOfRange {
                index,
                place_count: layout.place_count(),
            });
        }
        PlaceInsertionPoint::LeastAddedDistance => {
            least_added_distance_index(&layout.places, new_place.coordinates)
        }
    };
    let id = TripPlaceId(trip.next_place_id);
    let next_place_id = trip
        .next_place_id
        .checked_add(1)
        .ok_or(TripEditError::TooManyPlaces)?;
    layout.places.insert(
        index,
        TripPlace {
            id,
            name: new_place.name,
            coordinates: new_place.coordinates,
            station_search_radius: new_place.station_search_radius,
            window_override: None,
        },
    );
    trip.next_place_id = next_place_id;
    Ok(replace_itinerary(trip, &layout))
}

/// Changes one field of a place without touching the itinerary's structure.
fn update_place(
    trip: &mut Trip,
    place_id: TripPlaceId,
    update: impl FnOnce(&mut TripPlace),
) -> Result<TripEditNotices, TripEditError> {
    let place = match &mut trip.itinerary {
        Itinerary::Empty => None,
        Itinerary::OriginOnly(origin) => Some(origin).filter(|place| place.id == place_id),
        Itinerary::Route(route) => std::iter::once(&mut route.origin)
            .chain(
                route
                    .via_places
                    .iter_mut()
                    .map(|via_place| &mut via_place.place),
            )
            .chain(std::iter::once(&mut route.destination))
            .find(|place| place.id == place_id),
    };
    let place = place.ok_or(TripEditError::UnknownPlace(place_id))?;
    update(place);
    Ok(TripEditNotices::new())
}

/// Rebuilds the itinerary from a layout and returns the notices of the rebuild.
fn replace_itinerary(trip: &mut Trip, layout: &ItineraryLayout) -> TripEditNotices {
    let (itinerary, notices) = layout.build();
    trip.itinerary = itinerary;
    notices
}

/// An itinerary taken apart into its place order and the settings keyed by place.
///
/// Structural edits change the order and rebuild the itinerary from it. Stays and leg travel
/// modes follow their places, so a stay survives a reorder and a leg keeps its travel mode as
/// long as its two places stay adjacent.
struct ItineraryLayout {
    /// Places in travel order.
    places: Vec<TripPlace>,
    /// Stay per place that was a via place, or that an edit gave a stay.
    stays: SmallVec<[(TripPlaceId, PlaceStay); 16]>,
    /// Travel mode per leg, keyed by its departure and arrival place.
    leg_travel_modes: SmallVec<[((TripPlaceId, TripPlaceId), LegTravelMode); 16]>,
}

impl ItineraryLayout {
    /// Takes an itinerary apart. The itinerary itself stays unchanged.
    fn from_itinerary(itinerary: &Itinerary) -> Self {
        let places = itinerary.trip_places().cloned().collect();
        let mut stays = SmallVec::new();
        let mut leg_travel_modes = SmallVec::new();
        for leg in itinerary.legs() {
            if let Some(stay) = leg.stay_at_departure_place {
                stays.push((leg.departure_place.id, *stay));
            }
            leg_travel_modes.push((
                (leg.departure_place.id, leg.arrival_place.id),
                *leg.travel_mode,
            ));
        }
        Self {
            places,
            stays,
            leg_travel_modes,
        }
    }

    /// Returns the number of places as a `u16`. The place limit keeps it in range.
    #[allow(clippy::cast_possible_truncation)]
    fn place_count(&self) -> u16 {
        self.places.len() as u16
    }

    /// Returns the index of a place in travel order.
    fn index_of(&self, place_id: TripPlaceId) -> Result<usize, TripEditError> {
        self.places
            .iter()
            .position(|place| place.id == place_id)
            .ok_or(TripEditError::UnknownPlace(place_id))
    }

    /// Builds an itinerary from the place order.
    ///
    /// A new via place gets the default stay and a new pair of adjacent places gets a daytime
    /// leg. Every overnight leg whose places are no longer adjacent becomes a notice.
    fn build(&self) -> (Itinerary, TripEditNotices) {
        let travel_mode_between = |departure: &TripPlace, arrival: &TripPlace| {
            find_entry(&self.leg_travel_modes, &(departure.id, arrival.id))
                .unwrap_or(LegTravelMode::Daytime)
        };
        let itinerary = match self.places.as_slice() {
            [] => Itinerary::Empty,
            [origin] => Itinerary::OriginOnly(origin.clone()),
            [origin, via_places @ .., destination] => {
                let via_places = via_places
                    .iter()
                    .scan(origin, |previous_place, place| {
                        let via_place = ViaPlace {
                            arriving_leg_travel_mode: travel_mode_between(previous_place, place),
                            place: place.clone(),
                            stay: find_entry(&self.stays, &place.id).unwrap_or(PlaceStay::DEFAULT),
                        };
                        *previous_place = place;
                        Some(via_place)
                    })
                    .collect::<Vec<_>>();
                let last_departure = via_places
                    .last()
                    .map_or(origin, |via_place| &via_place.place);
                Itinerary::Route(ItineraryRoute {
                    final_leg_travel_mode: travel_mode_between(last_departure, destination),
                    origin: origin.clone(),
                    via_places,
                    destination: destination.clone(),
                })
            }
        };
        let is_adjacent_pair = |(departure_id, arrival_id): &(TripPlaceId, TripPlaceId)| {
            self.places
                .windows(2)
                .any(|pair| pair[0].id == *departure_id && pair[1].id == *arrival_id)
        };
        let notices = self
            .leg_travel_modes
            .iter()
            .filter(|(leg_key, travel_mode)| {
                travel_mode.is_overnight() && !is_adjacent_pair(leg_key)
            })
            .map(|((departure_place_id, arrival_place_id), _)| {
                TripEditNotice::OvernightOptionDropped {
                    departure_place_id: *departure_place_id,
                    arrival_place_id: *arrival_place_id,
                }
            })
            .collect();
        (itinerary, notices)
    }
}

/// Returns the value stored for a key in a small list of key and value pairs.
fn find_entry<K: PartialEq, V: Copy>(entries: &[(K, V)], key: &K) -> Option<V> {
    entries
        .iter()
        .find(|(entry_key, _)| entry_key == key)
        .map(|(_, value)| *value)
}

/// Replaces or adds the value for a key in a small list of key and value pairs.
fn set_entry<K: PartialEq, V, const N: usize>(
    entries: &mut SmallVec<[(K, V); N]>,
    key: K,
    value: V,
) {
    match entries.iter_mut().find(|(entry_key, _)| *entry_key == key) {
        Some(entry) => entry.1 = value,
        None => entries.push((key, value)),
    }
}

/// Returns the insertion index that adds the least straight-line distance to the itinerary.
///
/// Inserting between two places adds the detour through the new place. Inserting before the
/// first place or after the last adds the distance to that place. On a tie the place becomes the
/// new destination, because travellers usually add places in travel order.
fn least_added_distance_index(places: &[TripPlace], coordinates: GeoCoordinates) -> usize {
    let distance = |place: &TripPlace| place.coordinates.haversine_distance_meters(coordinates);
    let (Some(first), Some(last)) = (places.first(), places.last()) else {
        return 0;
    };
    let mut best_index = 0;
    let mut best_added_meters = distance(first);
    for (gap_index, pair) in places.windows(2).enumerate() {
        let added_meters = distance(&pair[0]) + distance(&pair[1])
            - pair[0]
                .coordinates
                .haversine_distance_meters(pair[1].coordinates);
        if added_meters < best_added_meters {
            best_index = gap_index + 1;
            best_added_meters = added_meters;
        }
    }
    if distance(last) <= best_added_meters {
        best_index = places.len();
    }
    best_index
}

#[cfg(test)]
mod tests {
    //! The tests build a trip with edits, change it and then try edits that are refused.

    use chrono::NaiveDate;

    use crate::coordinates::GeoCoordinates;
    use crate::edit::{
        NewTripPlace, PlaceInsertionPoint, TripEdit, TripEditNotices, TripEditOutcome, apply_edit,
    };
    use crate::history::TripHistory;
    use crate::itinerary::{Itinerary, PlaceStay, StationSearchRadius, TripPlaceId};
    use crate::itinerary_testing::overnight;
    use crate::trip::Trip;

    /// Amsterdam, as a name and coordinates.
    const AMSTERDAM: (&str, f64, f64) = ("Amsterdam", 52.378_9, 4.900_3);
    /// Berlin, as a name and coordinates.
    const BERLIN: (&str, f64, f64) = ("Berlin", 52.525_1, 13.369_4);
    /// Vienna, as a name and coordinates.
    const VIENNA: (&str, f64, f64) = ("Vienna", 48.185_2, 16.376_1);
    /// Rome, as a name and coordinates.
    const ROME: (&str, f64, f64) = ("Rome", 41.901_0, 12.500_7);

    /// Returns a place to add, with the default search radius.
    fn new_place(name: &str, latitude: f64, longitude: f64) -> NewTripPlace {
        NewTripPlace {
            name: name.into(),
            coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
            station_search_radius: StationSearchRadius::DEFAULT,
        }
    }

    /// Returns a trip with the places in order, which edits added one by one.
    fn trip_with_places(places: &[(&str, f64, f64)]) -> Trip {
        let mut trip = Trip::new("Test".into(), NaiveDate::from_ymd_opt(2026, 10, 1).unwrap());
        for (name, latitude, longitude) in places {
            let index = u16::try_from(trip.itinerary.place_count()).unwrap();
            apply_edit(
                &mut trip,
                TripEdit::AddPlace {
                    place: new_place(name, *latitude, *longitude),
                    insert_at: PlaceInsertionPoint::AtIndex(index),
                },
            )
            .unwrap();
        }
        trip
    }

    /// Returns the names of the places in travel order.
    fn names(trip: &Trip) -> Vec<&str> {
        trip.itinerary
            .trip_places()
            .map(|place| place.name.as_str())
            .collect()
    }

    /// Returns the ID of the place with the name.
    fn id_of(trip: &Trip, name: &str) -> TripPlaceId {
        trip.itinerary
            .trip_places()
            .find(|place| place.name == name)
            .unwrap()
            .id
    }

    /// Each added place moves the itinerary to the variant that fits its number of places.
    #[test]
    fn adding_places_moves_through_itinerary_variants() {
        let mut trip = trip_with_places(&[]);
        assert_eq!(trip.itinerary, Itinerary::Empty);
        trip = trip_with_places(&[AMSTERDAM]);
        assert!(matches!(trip.itinerary, Itinerary::OriginOnly(_)));
        trip = trip_with_places(&[AMSTERDAM, VIENNA, ROME]);
        let Itinerary::Route(route) = &trip.itinerary else {
            panic!("expected a route")
        };
        assert_eq!(route.via_places[0].stay, PlaceStay::DEFAULT);
    }

    /// An edit describes itself with the names of the places that it changes.
    #[test]
    fn edits_describe_themselves_with_place_names() {
        let trip = trip_with_places(&[("Amsterdam", 52.37, 4.90), ("Berlin", 52.52, 13.37)]);
        let berlin = trip.itinerary.trip_places().nth(1).unwrap().id;
        let describe = |edit: TripEdit| edit.describe(&trip).to_string();
        assert_eq!(describe(TripEdit::RemovePlace(berlin)), "Remove Berlin");
        assert_eq!(
            describe(TripEdit::SetLegTravelMode {
                arrival_place_id: berlin,
                travel_mode: overnight(),
            }),
            "Take a night train to Berlin"
        );
        assert_eq!(
            describe(TripEdit::RenamePlace {
                place_id: berlin,
                name: "Berlin Hbf".into(),
            }),
            "Rename Berlin to Berlin Hbf"
        );
    }

    /// The outcome of an edit holds the trip, the notices and what undo would take back.
    #[test]
    fn an_outcome_holds_the_trip_and_its_history() {
        let mut trip = trip_with_places(&[AMSTERDAM, VIENNA]);
        let mut history = TripHistory::default();
        let before = trip.clone();
        let edit = TripEdit::RenameTrip("Autumn".into());
        let description = edit.describe(&trip);
        let notices: TripEditNotices = apply_edit(&mut trip, edit).unwrap();
        history.record(before, &trip, description);
        let outcome = TripEditOutcome {
            trip,
            notices,
            history: history.state(),
        };
        assert_eq!(outcome.trip.name, "Autumn");
        assert!(outcome.notices.is_empty());
        assert_eq!(
            outcome.history.undo_description.as_deref(),
            Some("Rename the trip")
        );
    }

    /// The least added distance places Berlin between Amsterdam and Vienna.
    #[test]
    fn least_added_distance_puts_berlin_between_amsterdam_and_vienna() {
        let mut trip = trip_with_places(&[AMSTERDAM, VIENNA]);
        let (name, latitude, longitude) = BERLIN;
        apply_edit(
            &mut trip,
            TripEdit::AddPlace {
                place: new_place(name, latitude, longitude),
                insert_at: PlaceInsertionPoint::LeastAddedDistance,
            },
        )
        .unwrap();
        assert_eq!(names(&trip), ["Amsterdam", "Berlin", "Vienna"]);
    }

    /// A place past the destination becomes the new destination.
    #[test]
    fn least_added_distance_extends_past_the_destination() {
        let mut trip = trip_with_places(&[AMSTERDAM, BERLIN]);
        let (name, latitude, longitude) = VIENNA;
        apply_edit(
            &mut trip,
            TripEdit::AddPlace {
                place: new_place(name, latitude, longitude),
                insert_at: PlaceInsertionPoint::LeastAddedDistance,
            },
        )
        .unwrap();
        assert_eq!(names(&trip), ["Amsterdam", "Berlin", "Vienna"]);
    }

    /// With one place in the trip, the new place becomes the destination.
    #[test]
    fn least_added_distance_appends_to_a_single_place() {
        let mut trip = trip_with_places(&[AMSTERDAM]);
        let (name, latitude, longitude) = BERLIN;
        apply_edit(
            &mut trip,
            TripEdit::AddPlace {
                place: new_place(name, latitude, longitude),
                insert_at: PlaceInsertionPoint::LeastAddedDistance,
            },
        )
        .unwrap();
        assert_eq!(names(&trip), ["Amsterdam", "Berlin"]);
    }

    /// A new place does not get the ID of a removed place.
    ///
    /// The frontend refers to places by ID, so an old reference must not point at another place.
    #[test]
    fn removed_place_ids_are_not_reused() {
        let mut trip = trip_with_places(&[AMSTERDAM, VIENNA]);
        let vienna = id_of(&trip, "Vienna");
        apply_edit(&mut trip, TripEdit::RemovePlace(vienna)).unwrap();
        let (name, latitude, longitude) = ROME;
        apply_edit(
            &mut trip,
            TripEdit::AddPlace {
                place: new_place(name, latitude, longitude),
                insert_at: PlaceInsertionPoint::AtIndex(1),
            },
        )
        .unwrap();
        assert_ne!(id_of(&trip, "Rome"), vienna);
    }

    /// A reorder moves a place and keeps the settings that still apply.
    mod reorder {
        use crate::edit::tests::{AMSTERDAM, BERLIN, ROME, VIENNA, id_of, names, trip_with_places};
        use crate::edit::{TripEdit, TripEditNotice, apply_edit};
        use crate::itinerary::{Itinerary, LegTravelMode, PlaceStay};
        use crate::itinerary_testing::overnight;

        /// A stay moves with its place, and a separated overnight leg becomes a notice.
        #[test]
        fn reorder_keeps_stays_and_drops_broken_overnight_legs() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN, VIENNA, ROME]);
            let berlin = id_of(&trip, "Berlin");
            let vienna = id_of(&trip, "Vienna");
            let rome = id_of(&trip, "Rome");
            let three_nights = PlaceStay::Nights(3.try_into().unwrap());
            apply_edit(
                &mut trip,
                TripEdit::SetPlaceStay {
                    place_id: berlin,
                    stay: three_nights,
                },
            )
            .unwrap();
            apply_edit(
                &mut trip,
                TripEdit::SetLegTravelMode {
                    arrival_place_id: rome,
                    travel_mode: overnight(),
                },
            )
            .unwrap();

            let notices = apply_edit(
                &mut trip,
                TripEdit::ReorderPlace {
                    place_id: vienna,
                    new_index: 1,
                },
            )
            .unwrap();

            assert_eq!(names(&trip), ["Amsterdam", "Vienna", "Berlin", "Rome"]);
            assert_eq!(
                notices.as_slice(),
                [TripEditNotice::OvernightOptionDropped {
                    departure_place_id: vienna,
                    arrival_place_id: rome,
                }]
            );
            let Itinerary::Route(route) = &trip.itinerary else {
                panic!("expected a route")
            };
            assert_eq!(route.via_places[1].stay, three_nights);
            assert_eq!(route.final_leg_travel_mode, LegTravelMode::Daytime);
        }

        /// An overnight leg stays when its two places stay adjacent.
        #[test]
        fn reorder_keeps_overnight_leg_when_pair_stays_adjacent() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN, VIENNA, ROME]);
            let rome = id_of(&trip, "Rome");
            apply_edit(
                &mut trip,
                TripEdit::SetLegTravelMode {
                    arrival_place_id: rome,
                    travel_mode: overnight(),
                },
            )
            .unwrap();
            let berlin = id_of(&trip, "Berlin");
            let notices = apply_edit(
                &mut trip,
                TripEdit::ReorderPlace {
                    place_id: berlin,
                    new_index: 0,
                },
            )
            .unwrap();
            assert!(notices.is_empty());
            let Itinerary::Route(route) = &trip.itinerary else {
                panic!("expected a route")
            };
            assert_eq!(route.final_leg_travel_mode, overnight());
        }
    }

    /// A leg can have its own journey and its own minimum transfer time.
    mod leg_settings {
        use crate::edit::tests::{AMSTERDAM, BERLIN, VIENNA, id_of, trip_with_places};
        use crate::edit::{TripEdit, TripEditError, apply_edit, drop_choices_of_missing_legs};
        use crate::plan::{JourneyChoice, TrainLabel};
        use crate::time::{DurationMinutes, UnixTimeMinutes};
        use crate::trip::ChosenJourney;

        /// Returns a choice of a journey with one train.
        fn choice_of_one_train(number: &str) -> JourneyChoice {
            JourneyChoice {
                first_departure_time: UnixTimeMinutes(29_000_000),
                trains: smallvec::smallvec![TrainLabel {
                    category: "ICE".into(),
                    number: number.into(),
                    operator: "db-fernverkehr".into(),
                    agency: "DB Fernverkehr AG".into(),
                }],
            }
        }

        /// A journey choice stays until its leg disappears.
        #[test]
        fn a_journey_choice_stays_with_its_leg_until_the_leg_disappears() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN, VIENNA]);
            let berlin = id_of(&trip, "Berlin");
            let vienna = id_of(&trip, "Vienna");
            apply_edit(
                &mut trip,
                TripEdit::ChooseJourney {
                    arrival_place_id: berlin,
                    choice: Some(Box::new(choice_of_one_train("145"))),
                },
            )
            .unwrap();
            // A second choice for the same leg replaces the first.
            apply_edit(
                &mut trip,
                TripEdit::ChooseJourney {
                    arrival_place_id: berlin,
                    choice: Some(Box::new(choice_of_one_train("147"))),
                },
            )
            .unwrap();
            assert_eq!(trip.chosen_journeys.len(), 1);
            assert_eq!(trip.chosen_journeys[0].choice.trains[0].number, "147");

            // Renaming keeps the leg, and moving Berlin to the end removes it.
            apply_edit(
                &mut trip,
                TripEdit::RenamePlace {
                    place_id: vienna,
                    name: "Wien".into(),
                },
            )
            .unwrap();
            assert_eq!(trip.chosen_journeys.len(), 1);
            apply_edit(
                &mut trip,
                TripEdit::ReorderPlace {
                    place_id: berlin,
                    new_index: 2,
                },
            )
            .unwrap();
            assert_eq!(trip.chosen_journeys, Vec::new());
        }

        /// A minimum transfer time of a leg applies to that leg only.
        #[test]
        fn a_transfer_time_override_applies_to_its_leg_only() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN, VIENNA]);
            let amsterdam = id_of(&trip, "Amsterdam");
            let berlin = id_of(&trip, "Berlin");
            let vienna = id_of(&trip, "Vienna");
            let default = trip.preferences.minimum_transfer_time;
            apply_edit(
                &mut trip,
                TripEdit::SetLegMinimumTransferTime {
                    arrival_place_id: berlin,
                    minimum_transfer_time: Some(DurationMinutes(25)),
                },
            )
            .unwrap();
            assert_eq!(
                trip.minimum_transfer_time_of_leg(amsterdam, berlin),
                DurationMinutes(25)
            );
            assert_eq!(trip.minimum_transfer_time_of_leg(berlin, vienna), default);

            // A second override for the same leg replaces the first.
            apply_edit(
                &mut trip,
                TripEdit::SetLegMinimumTransferTime {
                    arrival_place_id: berlin,
                    minimum_transfer_time: Some(DurationMinutes(5)),
                },
            )
            .unwrap();
            assert_eq!(trip.leg_transfer_overrides.len(), 1);

            // Moving Berlin to the end removes the leg, and its override with it.
            apply_edit(
                &mut trip,
                TripEdit::ReorderPlace {
                    place_id: berlin,
                    new_index: 2,
                },
            )
            .unwrap();
            assert_eq!(trip.leg_transfer_overrides, Vec::new());
        }

        /// A cleared transfer time restores the trip-wide time.
        #[test]
        fn clearing_a_transfer_time_override_restores_the_trip_wide_time() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN]);
            let amsterdam = id_of(&trip, "Amsterdam");
            let berlin = id_of(&trip, "Berlin");
            apply_edit(
                &mut trip,
                TripEdit::SetLegMinimumTransferTime {
                    arrival_place_id: berlin,
                    minimum_transfer_time: Some(DurationMinutes(25)),
                },
            )
            .unwrap();
            apply_edit(
                &mut trip,
                TripEdit::SetLegMinimumTransferTime {
                    arrival_place_id: berlin,
                    minimum_transfer_time: None,
                },
            )
            .unwrap();
            assert_eq!(
                trip.minimum_transfer_time_of_leg(amsterdam, berlin),
                trip.preferences.minimum_transfer_time
            );
            assert_eq!(
                apply_edit(
                    &mut trip,
                    TripEdit::SetLegMinimumTransferTime {
                        arrival_place_id: amsterdam,
                        minimum_transfer_time: None,
                    }
                ),
                Err(TripEditError::PlaceHasNoArrivingLeg(amsterdam))
            );
        }

        /// Choices and transfer times of legs that the itinerary does not have are dropped.
        #[test]
        fn settings_of_missing_legs_are_dropped() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN]);
            let amsterdam = id_of(&trip, "Amsterdam");
            let berlin = id_of(&trip, "Berlin");
            // The trip has no leg from Berlin back to Amsterdam.
            trip.chosen_journeys.push(ChosenJourney {
                departure_place_id: berlin,
                arrival_place_id: amsterdam,
                choice: choice_of_one_train("145"),
            });
            drop_choices_of_missing_legs(&mut trip);
            assert_eq!(trip.chosen_journeys, Vec::new());
        }
    }

    /// A refused edit returns an error that names the reason.
    mod rejected_edits {
        use crate::edit::tests::{
            AMSTERDAM, BERLIN, ROME, VIENNA, id_of, new_place, trip_with_places,
        };
        use crate::edit::{
            MAXIMUM_PLACE_COUNT, PlaceInsertionPoint, TripEdit, TripEditError, apply_edit,
        };
        use crate::itinerary::{LegTravelMode, PlaceStay};

        /// The origin and the destination have no stay, and the origin has no arriving leg.
        ///
        /// A rejected edit leaves the trip as it was.
        #[test]
        fn origin_and_destination_reject_stays_and_origin_rejects_leg_mode() {
            let mut trip = trip_with_places(&[AMSTERDAM, VIENNA]);
            let amsterdam = id_of(&trip, "Amsterdam");
            let vienna = id_of(&trip, "Vienna");
            let before = trip.clone();
            assert_eq!(
                apply_edit(
                    &mut trip,
                    TripEdit::SetPlaceStay {
                        place_id: vienna,
                        stay: PlaceStay::DEFAULT
                    }
                ),
                Err(TripEditError::PlaceHasNoStay(vienna))
            );
            assert_eq!(
                apply_edit(
                    &mut trip,
                    TripEdit::SetLegTravelMode {
                        arrival_place_id: amsterdam,
                        travel_mode: LegTravelMode::Daytime,
                    }
                ),
                Err(TripEditError::PlaceHasNoArrivingLeg(amsterdam))
            );
            assert_eq!(trip, before);
        }

        /// The origin has no leg that a journey can be chosen for.
        #[test]
        fn the_origin_has_no_journey_to_choose() {
            let mut trip = trip_with_places(&[AMSTERDAM, BERLIN]);
            let amsterdam = id_of(&trip, "Amsterdam");
            assert_eq!(
                apply_edit(
                    &mut trip,
                    TripEdit::ChooseJourney {
                        arrival_place_id: amsterdam,
                        choice: None,
                    }
                ),
                Err(TripEditError::PlaceHasNoArrivingLeg(amsterdam))
            );
        }

        /// An index past the end of the itinerary is refused.
        #[test]
        fn an_index_past_the_end_is_refused() {
            let mut trip = trip_with_places(&[AMSTERDAM]);
            let (name, latitude, longitude) = ROME;
            let edit = TripEdit::AddPlace {
                place: new_place(name, latitude, longitude),
                insert_at: PlaceInsertionPoint::AtIndex(2),
            };
            assert_eq!(
                apply_edit(&mut trip, edit),
                Err(TripEditError::IndexOutOfRange {
                    index: 2,
                    place_count: 1
                })
            );
        }

        /// A full itinerary takes no more places.
        #[test]
        fn a_full_itinerary_takes_no_more_places() {
            let places = vec![AMSTERDAM; MAXIMUM_PLACE_COUNT];
            let mut trip = trip_with_places(&places);
            let (name, latitude, longitude) = ROME;
            let edit = TripEdit::AddPlace {
                place: new_place(name, latitude, longitude),
                insert_at: PlaceInsertionPoint::AtIndex(0),
            };
            assert_eq!(
                apply_edit(&mut trip, edit),
                Err(TripEditError::TooManyPlaces)
            );
        }
    }
}
