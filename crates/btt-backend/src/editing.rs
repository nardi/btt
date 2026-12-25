//! Applying an edit that the traveller made to a trip.

use btt_model::{CommandError, Trip, TripEdit, TripEditNotices, apply_edit};
use smol_str::SmolStr;

use crate::place_naming::{has_provisional_name, provisional_place_name};

/// The trip after an edit, before anything saves it.
pub struct PreparedEdit {
    /// The trip with the edit applied.
    pub trip: Trip,
    /// What the edit changed besides what the traveller asked for.
    pub notices: TripEditNotices,
    /// Text for the undo and redo buttons.
    pub description: SmolStr,
}

/// Applies an edit to a copy of a trip.
///
/// Moving a place that still has its provisional name also updates that name, so it keeps
/// matching the coordinates and reverse geocoding can replace it.
///
/// # Errors
///
/// Returns an error when the edit does not fit the trip.
pub fn prepare_edit(trip: &Trip, edit: TripEdit) -> Result<PreparedEdit, CommandError> {
    let mut trip = trip.clone();
    let description = edit.describe(&trip);
    let provisional_rename = match &edit {
        TripEdit::MovePlace {
            place_id,
            coordinates,
        } if trip
            .itinerary
            .place(*place_id)
            .is_some_and(has_provisional_name) =>
        {
            Some(TripEdit::RenamePlace {
                place_id: *place_id,
                name: provisional_place_name(*coordinates),
            })
        }
        _ => None,
    };
    let mut notices = apply_edit(&mut trip, edit).map_err(CommandError::InvalidEdit)?;
    if let Some(rename) = provisional_rename {
        notices.extend(apply_edit(&mut trip, rename).map_err(CommandError::InvalidEdit)?);
    }
    Ok(PreparedEdit {
        trip,
        notices,
        description,
    })
}

#[cfg(test)]
mod tests {
    //! Demonstrations for edits of a trip.
    //!
    //! Both apps save the result of `prepare_edit` and keep its description for the undo button.

    use std::num::NonZeroU32;

    use btt_model::{CommandError, GeoCoordinates, TripEdit, TripPlaceId};

    use crate::editing::{PreparedEdit, prepare_edit};
    use crate::place_naming::provisional_place_name;
    use crate::planning_testing::create_trip_to_krakow;

    /// An edit returns the changed trip and leaves the original trip as it was.
    #[test]
    fn an_edit_returns_a_changed_copy() {
        let trip = create_trip_to_krakow();

        let prepared: PreparedEdit =
            prepare_edit(&trip, TripEdit::RenameTrip("Summer".into())).unwrap();

        assert_eq!(prepared.trip.name, "Summer");
        assert_eq!(prepared.description, "Rename the trip");
        assert!(prepared.notices.is_empty());
        assert_eq!(trip.name, "Poland");
    }

    /// A moved place that has a provisional name gets the name of its new position.
    #[test]
    fn a_provisional_name_moves_with_its_place() {
        let start = GeoCoordinates::from_degrees(52.23, 21.01).unwrap();
        let target = GeoCoordinates::from_degrees(51.11, 17.04).unwrap();
        let trip = create_trip_to_krakow();
        let place_id = trip.itinerary.trip_places().next().unwrap().id;
        let rename = TripEdit::RenamePlace {
            place_id,
            name: provisional_place_name(start),
        };
        let trip = prepare_edit(&trip, rename).unwrap().trip;
        let trip = prepare_edit(
            &trip,
            TripEdit::MovePlace {
                place_id,
                coordinates: start,
            },
        )
        .unwrap()
        .trip;

        let moved = TripEdit::MovePlace {
            place_id,
            coordinates: target,
        };
        let prepared = prepare_edit(&trip, moved).unwrap();

        let place = prepared.trip.itinerary.place(place_id).unwrap();
        assert_eq!(place.name, provisional_place_name(target));
    }

    /// A moved place keeps a name that the traveller knows it by.
    #[test]
    fn a_given_name_stays_with_a_moved_place() {
        let trip = create_trip_to_krakow();
        let place_id = trip.itinerary.trip_places().next().unwrap().id;
        let moved = TripEdit::MovePlace {
            place_id,
            coordinates: GeoCoordinates::from_degrees(51.11, 17.04).unwrap(),
        };

        let prepared = prepare_edit(&trip, moved).unwrap();

        let place = prepared.trip.itinerary.place(place_id).unwrap();
        assert_eq!(place.name, "Warsaw");
    }

    /// An edit of a place that the trip does not have is invalid.
    #[test]
    fn an_edit_of_an_unknown_place_fails() {
        let trip = create_trip_to_krakow();
        let unknown = TripPlaceId(NonZeroU32::MAX);

        let result = prepare_edit(&trip, TripEdit::RemovePlace(unknown));

        assert!(matches!(result, Err(CommandError::InvalidEdit(_))));
    }
}
