//! Tables of stations with the codes that booking sites take, matched to a ride by position.

use btt_model::GeoCoordinates;
use smol_str::SmolStr;

/// The largest distance in metres between a station of a plan and a station of a table for them
/// to be the same place.
const MATCH_DISTANCE_METERS: f64 = 500.0;

/// A table of stations for one booking site.
#[derive(Debug, Clone)]
pub struct StationTable {
    /// Every station.
    pub stations: Vec<CodedStation>,
}

impl StationTable {
    /// Reads a table from CSV text with the columns code, name, latitude and longitude, after a
    /// header line. Rows that do not parse are left out.
    pub(crate) fn from_csv(text: &str) -> Self {
        let stations = text
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut fields = line.split(',');
                let (code, name) = (fields.next()?, fields.next()?);
                let latitude: f64 = fields.next()?.parse().ok()?;
                let longitude: f64 = fields.next()?.parse().ok()?;
                Some(CodedStation {
                    code: code.into(),
                    name: name.into(),
                    coordinates: GeoCoordinates::from_degrees(latitude, longitude).ok()?,
                })
            })
            .collect();
        Self { stations }
    }

    /// Returns the station within 500 m of a position, the nearest if several are.
    ///
    /// Several entries can share a position, such as `Berlin Hbf` and `Berlin Hbf (S-Bahn)`.
    /// Among those, a name without a part in brackets wins, because it names the whole station.
    pub fn station_near(&self, coordinates: GeoCoordinates) -> Option<&CodedStation> {
        self.station_within(coordinates, MATCH_DISTANCE_METERS)
    }

    /// Returns the nearest station within a distance in metres of a position, with the same
    /// preference among entries at one position as `station_near`.
    pub fn station_within(
        &self,
        coordinates: GeoCoordinates,
        maximum_distance_meters: f64,
    ) -> Option<&CodedStation> {
        self.stations
            .iter()
            .map(|station| {
                (
                    station,
                    station.coordinates.haversine_distance_meters(coordinates),
                )
            })
            .filter(|&(_, distance)| distance <= maximum_distance_meters)
            .min_by(|a, b| {
                a.1.total_cmp(&b.1)
                    .then_with(|| a.0.name.contains('(').cmp(&b.0.name.contains('(')))
            })
            .map(|(station, _)| station)
    }
}

/// A station with the code a booking site takes.
#[derive(Debug, Clone, PartialEq)]
pub struct CodedStation {
    /// The code, such as the UIC number 8500010 of Basel SBB for the SBB site, or the EVA
    /// number 8011160 of Berlin Hbf for the DB site.
    pub code: SmolStr,
    /// Name of the station as the booking site writes it.
    pub name: SmolStr,
    /// Where the station is.
    pub coordinates: GeoCoordinates,
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `StationTable`, which matches a position to the code that a booking
    //! site takes.

    use btt_model::GeoCoordinates;

    use crate::FareData;
    use crate::station_table::{CodedStation, StationTable};

    /// A position next to a Swiss station finds its UIC number.
    #[test]
    fn a_position_finds_the_swiss_station_next_to_it() {
        let data = FareData::bundled().unwrap();
        let basel = GeoCoordinates::from_degrees(47.5474, 7.5896).unwrap();
        assert_eq!(
            data.sbb_stations.station_near(basel).unwrap().code,
            "8500010"
        );
        let bern = GeoCoordinates::from_degrees(46.9490, 7.4392).unwrap();
        assert_eq!(
            data.sbb_stations.station_near(bern).unwrap().code,
            "8507000"
        );
        let amsterdam = GeoCoordinates::from_degrees(52.3791, 4.9003).unwrap();
        assert!(data.sbb_stations.station_near(amsterdam).is_none());
    }

    /// A larger maximum distance finds the nearest station of a table with few stations.
    #[test]
    fn a_wider_distance_finds_the_nearest_station_of_the_table() {
        let data = FareData::bundled().unwrap();
        let gesundbrunnen = GeoCoordinates::from_degrees(52.5489, 13.3883).unwrap();
        let sleeper = &data.european_sleeper_stations;
        assert!(sleeper.station_near(gesundbrunnen).is_none());
        assert_eq!(
            sleeper.station_within(gesundbrunnen, 5_000.0).unwrap().name,
            "Berlin Hbf"
        );
        assert!(sleeper.station_within(gesundbrunnen, 1_000.0).is_none());
    }

    /// Among the entries at one position, a name without brackets is the match.
    ///
    /// Such a name is the name of the whole station.
    #[test]
    fn the_whole_station_wins_over_a_part_of_it() {
        let position = GeoCoordinates::from_degrees(52.5256, 13.3696).unwrap();
        let entry = |code: &str, name: &str| CodedStation {
            code: code.into(),
            name: name.into(),
            coordinates: position,
        };
        let table = StationTable {
            stations: vec![entry("1", "Berlin Hbf (S-Bahn)"), entry("2", "Berlin Hbf")],
        };
        assert_eq!(table.station_near(position).unwrap().code, "2");
    }

    /// The DB table of the data files has the EVA number of a whole station.
    #[test]
    fn a_position_finds_the_db_station_and_prefers_the_whole_station() {
        let data = FareData::bundled().unwrap();
        let berlin = GeoCoordinates::from_degrees(52.5256, 13.3696).unwrap();
        let station = data.db_stations.station_near(berlin).unwrap();
        assert_eq!(station.code, "8011160");
        assert_eq!(station.name, "Berlin Hbf");
        let bremen = GeoCoordinates::from_degrees(53.0835, 8.8138).unwrap();
        assert_eq!(
            data.db_stations.station_near(bremen).unwrap().code,
            "8000050"
        );
    }
}
