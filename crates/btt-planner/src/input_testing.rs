//! A trip through four cities that the tests of several modules plan.
//!
//! The tests of the planning inputs and of the planning session edit the same kind of trip. The
//! items are in a module of their own, so that neither `tests` module imports from the other.

use btt_model::{
    GeoCoordinates, PlaceInsertionPoint, StationSearchRadius, Trip, TripEdit, TripPlaceId,
    apply_edit, edit::NewTripPlace,
};
use chrono::NaiveDate;

/// Builds a trip that starts on 1 October 2026 and visits places in order, each with a name, a
/// latitude and a longitude.
pub(crate) fn trip_with_places(places: &[(&str, f64, f64)]) -> Trip {
    let start_date = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
    let mut trip = Trip::new("Test".into(), start_date);
    for (name, latitude, longitude) in places {
        let index = u16::try_from(trip.itinerary.place_count()).unwrap();
        apply_edit(
            &mut trip,
            TripEdit::AddPlace {
                place: NewTripPlace {
                    name: (*name).into(),
                    coordinates: GeoCoordinates::from_degrees(*latitude, *longitude).unwrap(),
                    station_search_radius: StationSearchRadius::DEFAULT,
                },
                insert_at: PlaceInsertionPoint::AtIndex(index),
            },
        )
        .unwrap();
    }
    trip
}

/// The name, latitude and longitude of four cities, for a trip with three legs.
pub(crate) const FOUR_CITIES: [(&str, f64, f64); 4] = [
    ("Amsterdam", 52.378_9, 4.900_3),
    ("Berlin", 52.525_1, 13.369_4),
    ("Vienna", 48.185_2, 16.376_1),
    ("Rome", 41.901_0, 12.500_7),
];

/// Returns the identifier of the place at a position in the trip.
pub(crate) fn place_id(trip: &Trip, index: usize) -> TripPlaceId {
    trip.itinerary.trip_places().nth(index).unwrap().id
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the shared trip.

    use crate::input_testing::{FOUR_CITIES, place_id, trip_with_places};

    /// The trip visits the places in the order of the list.
    #[test]
    fn the_trip_visits_the_places_in_order() {
        let trip = trip_with_places(&FOUR_CITIES);
        assert_eq!(trip.itinerary.legs().count(), 3);
        for (index, (name, _, _)) in FOUR_CITIES.iter().enumerate() {
            let place = trip.itinerary.trip_places().nth(index).unwrap();
            assert_eq!(place.name, *name);
            assert_eq!(place.id, place_id(&trip, index));
        }
    }
}
