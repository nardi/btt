//! The station table that the rides of a leg plan refer to.
//!
//! A ride contains a small index for each of its stations, and the plan contains the table with
//! their names, positions and time zones. The router and the fare samples fill the table while
//! they convert the rides of the search.

use btt_model::{LegPlanStation, LegPlanStationIndex};
use btt_timetable::{BundleStationIndex, LoadedTimetableBundle};
use smallvec::SmallVec;

/// The station table of a leg plan while it is being filled.
#[derive(Default)]
pub(super) struct LegPlanStations {
    /// Bundle stations in table order.
    bundle_stations: SmallVec<[BundleStationIndex; 8]>,
    /// The table itself.
    pub(super) table: SmallVec<[LegPlanStation; 8]>,
}

impl LegPlanStations {
    /// Returns the table index of a bundle station, adding it on first use. Returns `None` once
    /// the table is full.
    pub(super) fn index_of(
        &mut self,
        bundle: &LoadedTimetableBundle,
        station: BundleStationIndex,
    ) -> Option<LegPlanStationIndex> {
        if let Some(position) = self
            .bundle_stations
            .iter()
            .position(|&known| known == station)
        {
            return Some(LegPlanStationIndex(u8::try_from(position).ok()?));
        }
        let index = LegPlanStationIndex(u8::try_from(self.table.len()).ok()?);
        self.bundle_stations.push(station);
        self.table.push(LegPlanStation {
            name: bundle.station_name(station).into(),
            coordinates: bundle.station_coordinates(station),
            time_zone: bundle.station_time_zone(station).into(),
        });
        Some(index)
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `LegPlanStations` on a bundle of two stations.

    use btt_model::{GeoCoordinates, LegPlanStationIndex};
    use btt_timetable::{
        BundleBuilder, BundleStationIndex, LoadedTimetableBundle, ServiceDayBitset, StationInput,
        TrainLabelInput, TripInput, TripStopInput,
    };
    use chrono::NaiveDate;

    use crate::bundle_router::plan_stations::LegPlanStations;

    /// Builds a bundle with one train from Berlin to Hamburg.
    fn bundle() -> LoadedTimetableBundle {
        let mut builder =
            BundleBuilder::new(NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(), 1, 1).unwrap();
        for (name, latitude, longitude) in [("Berlin", 52.525, 13.369), ("Hamburg", 53.553, 10.007)]
        {
            builder
                .add_station(StationInput {
                    name: name.into(),
                    coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
                    time_zone: "Europe/Berlin".into(),
                    trainline_station_id: None,
                })
                .unwrap();
        }
        let mut service_days = ServiceDayBitset::default();
        service_days.insert(0);
        let stop = |station, time| TripStopInput {
            station: BundleStationIndex(station),
            arrival: time,
            departure: time,
            boarding_allowed: true,
            alighting_allowed: true,
        };
        builder.add_trip(TripInput {
            stops: vec![stop(0, 480), stop(1, 590)],
            service_days,
            train_label: TrainLabelInput {
                category: "ICE".into(),
                number: "1".into(),
                agency: "DB Fernverkehr AG".into(),
                offers_berths: false,
            },
        });
        LoadedTimetableBundle::from_bundle(&builder.build().unwrap()).unwrap()
    }

    /// A station has one row in the table, in the order of first use.
    ///
    /// Two rides that meet at a station refer to the same row.
    #[test]
    fn a_station_is_added_once() {
        let bundle = bundle();
        let (berlin, hamburg) = (BundleStationIndex(0), BundleStationIndex(1));
        let mut stations = LegPlanStations::default();
        let indices = [hamburg, berlin, hamburg].map(|station| stations.index_of(&bundle, station));
        assert_eq!(
            indices,
            [0, 1, 0].map(|position| Some(LegPlanStationIndex(position)))
        );
        let names: Vec<&str> = stations
            .table
            .iter()
            .map(|station| station.name.as_str())
            .collect();
        assert_eq!(names, ["Hamburg", "Berlin"]);
    }
}
