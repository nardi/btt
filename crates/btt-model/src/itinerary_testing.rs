//! Places and travel modes that the tests in several modules build itineraries from.

use std::num::NonZeroU32;

use crate::coordinates::GeoCoordinates;
use crate::itinerary::{
    LegTravelMode, OvernightLegOptions, StationSearchRadius, TripPlace, TripPlaceId,
};

/// Returns a place with the default search radius and no windows of its own.
pub(crate) fn place(id: u32, name: &str, latitude: f64, longitude: f64) -> TripPlace {
    TripPlace {
        id: TripPlaceId(NonZeroU32::new(id).unwrap()),
        name: name.into(),
        coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
        station_search_radius: StationSearchRadius::DEFAULT,
        window_override: None,
    }
}

/// Returns the travel mode of an overnight leg with the default options.
pub(crate) fn overnight() -> LegTravelMode {
    LegTravelMode::Overnight(OvernightLegOptions::DEFAULT)
}

#[cfg(test)]
mod tests {
    //! Demonstrations for an itinerary that is built from the helpers.

    use crate::itinerary::{Itinerary, ItineraryRoute};
    use crate::itinerary_testing::{overnight, place};

    /// Two places and an overnight travel mode form a trip with one leg.
    #[test]
    fn two_places_form_an_overnight_leg() {
        let itinerary = Itinerary::Route(ItineraryRoute {
            origin: place(1, "Vienna", 48.1852, 16.3761),
            via_places: Vec::new(),
            final_leg_travel_mode: overnight(),
            destination: place(2, "Rome", 41.901, 12.5007),
        });
        let leg = itinerary.legs().next().unwrap();
        assert_eq!(leg.departure_place.name, "Vienna");
        assert_eq!(leg.arrival_place.id.0.get(), 2);
        assert!(leg.travel_mode.is_overnight());
    }
}
