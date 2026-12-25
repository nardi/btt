//! Results of searching for places by name or by position.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use specta::Type;

use crate::coordinates::GeoCoordinates;

/// A place found by a geocoding search.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PlaceSearchResult {
    /// Name of the place, such as "Vienna" or "Wien Hauptbahnhof".
    pub name: SmolStr,
    /// Context that tells places with the same name apart, such as "Lower Austria, Austria".
    pub context: SmolStr,
    /// Location of the place.
    pub coordinates: GeoCoordinates,
}

#[cfg(test)]
mod tests {
    //! The tests construct results as a search for a name returns them.

    use crate::coordinates::GeoCoordinates;
    use crate::place_search::PlaceSearchResult;

    /// The context tells places with the same name apart.
    #[test]
    fn places_with_one_name_differ_in_their_context() {
        let austria = PlaceSearchResult {
            name: "Vienna".into(),
            context: "Austria".into(),
            coordinates: GeoCoordinates::from_degrees(48.2084, 16.3725).unwrap(),
        };
        let virginia = PlaceSearchResult {
            name: "Vienna".into(),
            context: "Virginia, United States".into(),
            coordinates: GeoCoordinates::from_degrees(38.9014, -77.2652).unwrap(),
        };
        assert_eq!(austria.name, virginia.name);
        assert_ne!(austria.context, virginia.context);
        let distance = austria
            .coordinates
            .haversine_distance_meters(virginia.coordinates);
        assert!(distance > 7_000_000.0, "{distance}");
    }
}
