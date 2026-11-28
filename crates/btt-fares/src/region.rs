//! The regions that set the prices of regional trains in some countries, by their NUTS code.
//!
//! The regions are the NUTS 1 regions of France and Germany and the NUTS 2 regions of Italy
//! and Spain, from the NUTS 2021 file of GISCO at a scale of 1:20 million. These are the
//! levels of the French régions, the German states, the Italian regioni and the Spanish
//! comunidades autónomas.

use std::sync::LazyLock;

use btt_model::GeoCoordinates;
use serde::Deserialize;
use smol_str::SmolStr;

/// The regions as they are compiled in.
const REGIONS_GEOJSON: &str = include_str!("../../../data/fares/regions.geojson");

/// The regions, read from `REGIONS_GEOJSON` on first use.
static REGIONS: LazyLock<Vec<Region>> = LazyLock::new(|| {
    let collection: FeatureCollection =
        serde_json::from_str(REGIONS_GEOJSON).expect("The compiled-in regions are valid GeoJSON.");
    collection.features.into_iter().map(Region::new).collect()
});

/// Returns the NUTS code of the region at a point, or an empty name when no region of the file
/// holds it. The coarse scale of the file can put a point on a coast or a border outside
/// its region.
pub fn region_at(coordinates: GeoCoordinates) -> SmolStr {
    let point = (
        coordinates.longitude.degrees(),
        coordinates.latitude.degrees(),
    );
    REGIONS
        .iter()
        .find(|region| region.contains(point))
        .map_or_else(SmolStr::default, |region| region.code.clone())
}

/// A GeoJSON feature collection with only the fields that the regions use.
#[derive(Deserialize)]
struct FeatureCollection {
    /// The regions.
    features: Vec<Feature>,
}

/// A GeoJSON feature of one region.
#[derive(Deserialize)]
struct Feature {
    /// The code and the name of the region.
    properties: Properties,
    /// The area of the region.
    geometry: MultiPolygon,
}

/// The properties of a region.
#[derive(Deserialize)]
struct Properties {
    /// The NUTS code.
    id: SmolStr,
}

/// A GeoJSON multipolygon, as rings of longitude and latitude in degrees.
#[derive(Deserialize)]
struct MultiPolygon {
    /// Each polygon as its outer ring followed by its holes.
    coordinates: Vec<Vec<Vec<(f64, f64)>>>,
}

/// One region with its polygons and their bounding box.
struct Region {
    /// The NUTS code.
    code: SmolStr,
    /// Each polygon as its outer ring followed by its holes.
    polygons: Vec<Vec<Vec<(f64, f64)>>>,
    /// The lowest longitude and latitude of the region.
    minimum: (f64, f64),
    /// The highest longitude and latitude of the region.
    maximum: (f64, f64),
}

impl Region {
    /// Returns the region of a feature with its bounding box.
    fn new(feature: Feature) -> Self {
        let polygons = feature.geometry.coordinates;
        let points = polygons.iter().flatten().flatten();
        let mut minimum = (f64::INFINITY, f64::INFINITY);
        let mut maximum = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(longitude, latitude) in points {
            minimum = (minimum.0.min(longitude), minimum.1.min(latitude));
            maximum = (maximum.0.max(longitude), maximum.1.max(latitude));
        }
        Self {
            code: feature.properties.id,
            polygons,
            minimum,
            maximum,
        }
    }

    /// Returns whether a point of longitude and latitude is inside the region. A point is
    /// inside a polygon when it is inside its outer ring and outside each of its holes.
    fn contains(&self, point: (f64, f64)) -> bool {
        let in_box = (self.minimum.0..=self.maximum.0).contains(&point.0)
            && (self.minimum.1..=self.maximum.1).contains(&point.1);
        in_box
            && self.polygons.iter().any(|rings| {
                let mut rings = rings.iter();
                rings
                    .next()
                    .is_some_and(|outer| ring_contains(outer, point))
                    && rings.all(|hole| !ring_contains(hole, point))
            })
    }
}

/// Returns whether a point is inside a ring, by the even-odd rule of ray casting.
fn ring_contains(ring: &[(f64, f64)], point: (f64, f64)) -> bool {
    let (x, y) = point;
    let mut inside = false;
    for (index, &(x_start, y_start)) in ring.iter().enumerate() {
        let (x_end, y_end) = ring[(index + 1) % ring.len()];
        let crosses = (y_start > y) != (y_end > y)
            && x < x_start + (y - y_start) * (x_end - x_start) / (y_end - y_start);
        if crosses {
            inside = !inside;
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the region at a latitude and a longitude in degrees.
    fn region(latitude: f64, longitude: f64) -> SmolStr {
        region_at(GeoCoordinates::from_degrees(latitude, longitude).unwrap())
    }

    #[test]
    fn stations_are_in_their_regions() {
        // Milano Centrale, Napoli Centrale, Lyon Part-Dieu, Sevilla Santa Justa and
        // München Hauptbahnhof.
        assert_eq!(region(45.486, 9.204), "ITC4");
        assert_eq!(region(40.853, 14.272), "ITF3");
        assert_eq!(region(45.760, 4.859), "FRK");
        assert_eq!(region(37.392, -5.975), "ES61");
        assert_eq!(region(48.140, 11.558), "DE2");
    }

    #[test]
    fn a_point_outside_the_countries_has_no_region() {
        // Bern.
        assert_eq!(region(46.949, 7.439), "");
    }
}
