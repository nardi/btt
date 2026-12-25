//! The names that places get before reverse geocoding finds their town.

use btt_model::{GeoCoordinates, Trip, TripPlace, TripPlaceId};
use rustc_hash::FxHashSet;
use smol_str::{SmolStr, format_smolstr};

/// Returns the name a place gets until reverse geocoding finds a better one, such as
/// "48.2085° N, 16.3725° E".
pub fn provisional_place_name(coordinates: GeoCoordinates) -> SmolStr {
    let latitude = coordinates.latitude.degrees();
    let longitude = coordinates.longitude.degrees();
    let north_or_south = if latitude < 0.0 { 'S' } else { 'N' };
    let east_or_west = if longitude < 0.0 { 'W' } else { 'E' };
    format_smolstr!(
        "{:.4}° {north_or_south}, {:.4}° {east_or_west}",
        latitude.abs(),
        longitude.abs()
    )
}

/// Returns whether a place still has the name made from its coordinates.
pub fn has_provisional_name(place: &TripPlace) -> bool {
    place.name == provisional_place_name(place.coordinates)
}

/// The places of an open trip that arrived from another device.
///
/// The device that added a place looks up its name. If two devices named the place at the same
/// time, the trip would become two copies.
#[derive(Debug, Default)]
pub struct PlacesFromElsewhere(FxHashSet<TripPlaceId>);

impl PlacesFromElsewhere {
    /// Records the places that a version from another device added to an open trip.
    pub fn record_replacement(&mut self, before: &Trip, after: &Trip) {
        let known_places: FxHashSet<TripPlaceId> = before
            .itinerary
            .trip_places()
            .map(|place| place.id)
            .collect();
        self.0.extend(
            after
                .itinerary
                .trip_places()
                .map(|place| place.id)
                .filter(|place_id| !known_places.contains(place_id)),
        );
    }

    /// Lists the places with a provisional name that this device must look up.
    pub fn list_places_to_name<'trip>(
        &self,
        trip: &'trip Trip,
    ) -> impl Iterator<Item = &'trip TripPlace> {
        trip.itinerary
            .trip_places()
            .filter(|place| has_provisional_name(place) && !self.0.contains(&place.id))
    }
}

#[cfg(test)]
mod tests {
    use btt_model::edit::NewTripPlace;
    use btt_model::{PlaceInsertionPoint, StationSearchRadius, TripEdit};

    use super::*;

    fn add_provisional_place(trip: &mut Trip, latitude: f64) {
        let coordinates = GeoCoordinates::from_degrees(latitude, 4.9).unwrap();
        trip.apply_edit(TripEdit::AddPlace {
            place: NewTripPlace {
                name: provisional_place_name(coordinates),
                coordinates,
                station_search_radius: StationSearchRadius::DEFAULT,
            },
            insert_at: PlaceInsertionPoint::LeastAddedDistance,
        })
        .unwrap();
    }

    #[test]
    fn places_from_another_device_are_not_named() {
        let mut trip = Trip::new("Trip".into(), chrono::NaiveDate::default());
        add_provisional_place(&mut trip, 52.0);
        let own_place = trip.itinerary.trip_places().next().unwrap().id;
        let mut remote_trip = trip.clone();
        add_provisional_place(&mut remote_trip, 53.0);
        let mut places = PlacesFromElsewhere::default();
        places.record_replacement(&trip, &remote_trip);
        let to_name: Vec<_> = places
            .list_places_to_name(&remote_trip)
            .map(|place| place.id)
            .collect();
        assert_eq!(to_name, [own_place]);
    }

    #[test]
    fn provisional_names_show_hemispheres() {
        let vienna = GeoCoordinates::from_degrees(48.208_49, 16.372_52).unwrap();
        assert_eq!(provisional_place_name(vienna), "48.2085° N, 16.3725° E");
        let lisbon = GeoCoordinates::from_degrees(38.722_2, -9.139_3).unwrap();
        assert_eq!(provisional_place_name(lisbon), "38.7222° N, 9.1393° W");
    }
}
