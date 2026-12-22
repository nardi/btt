//! Single-train rides picked across the bundle, for collecting the live fares that seed the
//! price model.

use std::collections::BTreeMap;

use btt_model::{LegPlanStation, TrainRide, is_peak_departure};
use btt_router::{MinutesSinceBundleStart, RaptorRide};
use btt_timetable::{BundleStationIndex, BundleTripIndex, RaptorRouteIndex};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use rustc_hash::FxHashSet;
use smol_str::SmolStr;

use super::{LegPlanStations, MINUTES_PER_DAY, TimetableBundleRouter};
use crate::pricing::JourneyPricer;

/// How many picks a sample may try per ride it asks for. Picks fail on days a trip does not
/// run and on stops where boarding or alighting is not allowed.
const ATTEMPTS_PER_RIDE: usize = 30;

/// How the rides of a fare sample are picked. Each design answers another question about fares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FareSampleDesign {
    /// Picks a stop pattern first and then one of its trips, so rare patterns count as much as
    /// frequent ones.
    StopPatterns,
    /// Picks a trip among all trips of the operator, so a line with more trains gets more rides.
    Trips,
    /// Picks routes that differ in their two stations, in either direction, with one ride each.
    StationPairs,
    /// Picks routes as `StationPairs` does, only between stations that follow each other on a
    /// trip. These are the shortest rides, which show the lowest price steps.
    NeighbouringStations,
    /// Picks routes and gives each the four rides of `AUDIT_DEPARTURES`, which differ in the
    /// day, the time of day or the direction. A fixed fare is the same for the three rides in
    /// one direction, unless the tariff changes between the days.
    FareAudit,
}

impl FareSampleDesign {
    /// Returns the design with a name from `text`, or `None` for any other name.
    pub fn from_text(text: &str) -> Option<Self> {
        match text {
            "stop-patterns" => Some(Self::StopPatterns),
            "trips" => Some(Self::Trips),
            "station-pairs" => Some(Self::StationPairs),
            "neighbouring-stations" => Some(Self::NeighbouringStations),
            "fare-audit" => Some(Self::FareAudit),
            _ => None,
        }
    }
}

/// Which day of the sample a ride of the audit departs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuditDay {
    /// The first day.
    First,
    /// The last day.
    Last,
}

/// Which way a ride of the audit goes between the two stations of its route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuditDirection {
    /// The way that the first ride goes.
    Outward,
    /// The opposite way.
    Return,
}

/// When and in which direction a ride of the audit departs.
struct AuditDeparture {
    /// The day of the departure.
    day: AuditDay,
    /// Whether the train departs at peak time.
    peak: bool,
    /// The direction of the ride.
    direction: AuditDirection,
}

/// The rides of one route in an audit. Each ride after the first differs from it in one respect,
/// so a different price has one cause.
const AUDIT_DEPARTURES: [AuditDeparture; 4] = [
    AuditDeparture {
        day: AuditDay::First,
        peak: true,
        direction: AuditDirection::Outward,
    },
    AuditDeparture {
        day: AuditDay::First,
        peak: false,
        direction: AuditDirection::Outward,
    },
    AuditDeparture {
        day: AuditDay::Last,
        peak: true,
        direction: AuditDirection::Outward,
    },
    AuditDeparture {
        day: AuditDay::First,
        peak: true,
        direction: AuditDirection::Return,
    },
];

/// The number of station pairs that the trains of one category connect without a change, for one
/// operator. A pair counts once for both directions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationPairCount {
    /// The operator as the app names it.
    pub operator: SmolStr,
    /// The category of the trains.
    pub category: SmolStr,
    /// The number of distinct pairs.
    pub pairs: usize,
    /// How many of the pairs are neighbouring stops on a trip.
    pub neighbouring_pairs: usize,
    /// The number of departures of a trip from its first stop over the validity of the bundle.
    pub departures: usize,
}

/// Two stops of a stop pattern where a traveller can board and then alight.
#[derive(Debug, Clone, Copy)]
struct PatternRide {
    /// The stop pattern.
    route: RaptorRouteIndex,
    /// Position of the boarding stop.
    boarding: u16,
    /// Position of the alighting stop.
    alighting: u16,
}

/// A ride picked for its fare, with the stations it refers to.
pub struct FareSampleRide {
    /// The ride, with stations that index `stations`.
    pub ride: TrainRide,
    /// The stations of the ride.
    pub stations: Vec<LegPlanStation>,
}

/// A small generator of pseudo-random numbers by the `SplitMix64` method, so the same seed
/// picks the same rides from the same bundle.
struct SplitMixGenerator(u64);

impl SplitMixGenerator {
    /// Returns the next number.
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// Returns a number below `bound`, which must not be zero.
    fn below(&mut self, bound: usize) -> usize {
        // The remainder is below `bound`, so it fits in `usize`.
        #[expect(clippy::cast_possible_truncation)]
        let index = (self.next() % bound as u64) as usize;
        index
    }

    /// Puts items in a random order.
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            items.swap(last, self.below(last + 1));
        }
    }
}

impl<P: JourneyPricer> TimetableBundleRouter<P> {
    /// Picks rides of each operator's trains by a design, on some of `days`. `per_operator` is
    /// the largest number of rides per operator, or the largest number of routes for
    /// `FareSampleDesign::FareAudit`. An operator gets fewer when its trains do not have as many.
    /// A day outside the validity of the bundle is never picked.
    pub fn fare_sample_rides(
        &self,
        design: FareSampleDesign,
        operators: &[&str],
        per_operator: usize,
        days: &[NaiveDate],
        seed: u64,
    ) -> Vec<FareSampleRide> {
        let validity_start = self.bundle.validity_start();
        let service_days: Vec<u16> = days
            .iter()
            .filter_map(|day| u16::try_from((*day - validity_start).num_days()).ok())
            .filter(|&day| day < self.bundle.validity_days())
            .collect();
        if service_days.is_empty() || per_operator == 0 {
            return Vec::new();
        }
        let routes_by_operator = self.routes_by_operator();
        let mut random = SplitMixGenerator(seed);
        operators
            .iter()
            .filter_map(|&operator| routes_by_operator.get(operator))
            .flat_map(|routes| match design {
                FareSampleDesign::StopPatterns | FareSampleDesign::Trips => {
                    self.random_rides(design, routes, per_operator, &service_days, &mut random)
                }
                FareSampleDesign::StationPairs | FareSampleDesign::NeighbouringStations => self
                    .station_pair_rides(design, routes, per_operator, &service_days, &mut random),
                FareSampleDesign::FareAudit => {
                    self.audit_rides(routes, per_operator, &service_days, &mut random)
                }
            })
            .collect()
    }

    /// Counts the station pairs of each operator and category, in the order of their names.
    pub fn station_pair_counts(&self) -> Vec<StationPairCount> {
        let mut counts = Vec::new();
        for (operator, routes) in self.routes_by_operator() {
            let mut routes_by_category: BTreeMap<&str, Vec<RaptorRouteIndex>> = BTreeMap::new();
            for route in routes {
                routes_by_category
                    .entry(self.first_trip_label(route).0)
                    .or_default()
                    .push(route);
            }
            for (category, routes) in routes_by_category {
                let departures = routes
                    .iter()
                    .flat_map(|&route| {
                        let route = self.bundle.route(route);
                        (0..route.trip_count)
                            .map(move |offset| BundleTripIndex(route.first_trip_index + offset))
                    })
                    .map(|trip| {
                        let days = self.bundle.trip_service_days(trip);
                        (0..self.bundle.validity_days())
                            .filter(|&day| days.runs_on(day))
                            .count()
                    })
                    .sum();
                counts.push(StationPairCount {
                    operator: operator.clone(),
                    category: category.into(),
                    pairs: self
                        .rides_by_station_pair(&routes, FareSampleDesign::StationPairs)
                        .len(),
                    neighbouring_pairs: self
                        .rides_by_station_pair(&routes, FareSampleDesign::NeighbouringStations)
                        .len(),
                    departures,
                });
            }
        }
        counts
    }

    /// Returns the category and the agency of the first trip of a stop pattern.
    fn first_trip_label(&self, route: RaptorRouteIndex) -> (&str, &str) {
        let first_trip = BundleTripIndex(self.bundle.route(route).first_trip_index);
        let (category, _, agency) = self.bundle.trip_train_label(first_trip);
        (category, agency)
    }

    /// Returns the stop patterns of each operator, by the operator of their first trip.
    fn routes_by_operator(&self) -> BTreeMap<SmolStr, Vec<RaptorRouteIndex>> {
        let mut routes_by_operator: BTreeMap<SmolStr, Vec<RaptorRouteIndex>> = BTreeMap::new();
        for route_index in 0..self.bundle.route_count() {
            let index = RaptorRouteIndex(u32::try_from(route_index).unwrap_or(u32::MAX));
            let route = self.bundle.route(index);
            if route.trip_count == 0 || route.stop_count < 2 {
                continue;
            }
            let (category, agency) = self.first_trip_label(index);
            routes_by_operator
                .entry(self.operators.operator_of(agency, category))
                .or_default()
                .push(index);
        }
        routes_by_operator
    }

    /// Picks rides from a random stop to a later one, each on a random trip. The rides span
    /// distances from one stop to the whole trip.
    fn random_rides(
        &self,
        design: FareSampleDesign,
        routes: &[RaptorRouteIndex],
        ride_count: usize,
        service_days: &[u16],
        random: &mut SplitMixGenerator,
    ) -> Vec<FareSampleRide> {
        // The stop pattern of every trip, when each trip has the same chance.
        let choices: Vec<RaptorRouteIndex> = match design {
            FareSampleDesign::Trips => routes
                .iter()
                .flat_map(|&route| {
                    std::iter::repeat_n(route, self.bundle.route(route).trip_count as usize)
                })
                .collect(),
            _ => routes.to_vec(),
        };
        let mut picked = FxHashSet::default();
        let mut samples = Vec::new();
        for _ in 0..ride_count * ATTEMPTS_PER_RIDE {
            if samples.len() == ride_count {
                break;
            }
            let route_index = choices[random.below(choices.len())];
            let route = self.bundle.route(route_index);
            let trip_offset = u32::try_from(random.below(route.trip_count as usize)).unwrap_or(0);
            let service_day = service_days[random.below(service_days.len())];
            let stop_count = usize::from(route.stop_count);
            let boarding = u16::try_from(random.below(stop_count - 1)).unwrap_or(0);
            let alighting = boarding
                + 1
                + u16::try_from(random.below(stop_count - 1 - usize::from(boarding))).unwrap_or(0);
            let ride = PatternRide {
                route: route_index,
                boarding,
                alighting,
            };
            if !self.is_sold(ride)
                || !picked.insert((route_index, trip_offset, boarding, alighting, service_day))
            {
                continue;
            }
            samples.extend(self.fare_sample_ride(ride, trip_offset, service_day));
        }
        samples
    }

    /// Picks random station pairs and one random ride for each.
    fn station_pair_rides(
        &self,
        design: FareSampleDesign,
        routes: &[RaptorRouteIndex],
        pair_count: usize,
        service_days: &[u16],
        random: &mut SplitMixGenerator,
    ) -> Vec<FareSampleRide> {
        let mut pairs: Vec<Vec<PatternRide>> = self
            .rides_by_station_pair(routes, design)
            .into_values()
            .collect();
        random.shuffle(&mut pairs);
        pairs
            .iter()
            .filter_map(|rides| {
                (0..ATTEMPTS_PER_RIDE).find_map(|_| {
                    let ride = rides[random.below(rides.len())];
                    let trip_count = self.bundle.route(ride.route).trip_count as usize;
                    let trip_offset = u32::try_from(random.below(trip_count)).unwrap_or(0);
                    let service_day = service_days[random.below(service_days.len())];
                    self.fare_sample_ride(ride, trip_offset, service_day)
                })
            })
            .take(pair_count)
            .collect()
    }

    /// Picks random routes that have a ride for each of `AUDIT_DEPARTURES`, all on trains of one
    /// category, and returns these rides route by route.
    fn audit_rides(
        &self,
        routes: &[RaptorRouteIndex],
        route_count: usize,
        service_days: &[u16],
        random: &mut SplitMixGenerator,
    ) -> Vec<FareSampleRide> {
        let (Some(&first_day), Some(&last_day)) =
            (service_days.iter().min(), service_days.iter().max())
        else {
            return Vec::new();
        };
        let mut routes_by_category: BTreeMap<&str, Vec<RaptorRouteIndex>> = BTreeMap::new();
        for &route in routes {
            routes_by_category
                .entry(self.first_trip_label(route).0)
                .or_default()
                .push(route);
        }
        let mut pairs: Vec<Vec<PatternRide>> = routes_by_category
            .values()
            .flat_map(|routes| {
                self.rides_by_station_pair(routes, FareSampleDesign::StationPairs)
                    .into_values()
            })
            .collect();
        random.shuffle(&mut pairs);
        pairs
            .iter()
            .filter_map(|rides| {
                let outward = self.boarding_station(rides[0]);
                AUDIT_DEPARTURES
                    .iter()
                    .map(|departure| {
                        let service_day = match departure.day {
                            AuditDay::First => first_day,
                            AuditDay::Last => last_day,
                        };
                        let mut trips: Vec<(PatternRide, u32)> = rides
                            .iter()
                            .filter(|&&ride| {
                                (self.boarding_station(ride) == outward)
                                    == (departure.direction == AuditDirection::Outward)
                            })
                            .flat_map(|&ride| {
                                (0..self.bundle.route(ride.route).trip_count)
                                    .map(move |trip_offset| (ride, trip_offset))
                            })
                            .filter(|&(ride, trip_offset)| {
                                self.local_departure(ride, trip_offset, service_day)
                                    .is_some_and(|local| is_peak_departure(local) == departure.peak)
                            })
                            .collect();
                        random.shuffle(&mut trips);
                        trips.into_iter().find_map(|(ride, trip_offset)| {
                            self.fare_sample_ride(ride, trip_offset, service_day)
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .take(route_count)
            .flatten()
            .collect()
    }

    /// Returns the rides of some stop patterns by their two stations, with the lower station
    /// index first, so both directions have the same key.
    fn rides_by_station_pair(
        &self,
        routes: &[RaptorRouteIndex],
        design: FareSampleDesign,
    ) -> BTreeMap<(u32, u32), Vec<PatternRide>> {
        let mut rides_by_pair: BTreeMap<(u32, u32), Vec<PatternRide>> = BTreeMap::new();
        for &route_index in routes {
            let route = self.bundle.route(route_index);
            for boarding in 0..route.stop_count {
                let end = match design {
                    FareSampleDesign::NeighbouringStations => (boarding + 2).min(route.stop_count),
                    _ => route.stop_count,
                };
                for alighting in boarding + 1..end {
                    let ride = PatternRide {
                        route: route_index,
                        boarding,
                        alighting,
                    };
                    let from = self.boarding_station(ride).0;
                    let to = self.bundle.pattern_stop(&route, alighting).station().0;
                    // A circular trip can stop at a station twice.
                    if from != to && self.is_sold(ride) {
                        rides_by_pair
                            .entry((from.min(to), from.max(to)))
                            .or_default()
                            .push(ride);
                    }
                }
            }
        }
        rides_by_pair
    }

    /// Returns the station where a ride starts.
    fn boarding_station(&self, ride: PatternRide) -> BundleStationIndex {
        self.bundle
            .pattern_stop(&self.bundle.route(ride.route), ride.boarding)
            .station()
    }

    /// Returns whether a traveller can board at the first stop of a ride and alight at the last.
    fn is_sold(&self, ride: PatternRide) -> bool {
        let route = self.bundle.route(ride.route);
        self.bundle
            .pattern_stop(&route, ride.boarding)
            .boarding_allowed()
            && self
                .bundle
                .pattern_stop(&route, ride.alighting)
                .alighting_allowed()
    }

    /// Returns the departure of a ride on the clock of its boarding station.
    fn local_departure(
        &self,
        ride: PatternRide,
        trip_offset: u32,
        service_day: u16,
    ) -> Option<NaiveDateTime> {
        let route = self.bundle.route(ride.route);
        let minutes = self
            .bundle
            .stop_event(&route, trip_offset, ride.boarding)
            .departure
            .0;
        let unix_minutes = i64::from(self.bundle_start_unix_minutes)
            + i64::from(service_day) * i64::from(MINUTES_PER_DAY)
            + i64::from(minutes);
        let time_zone: Tz = self
            .bundle
            .station_time_zone(self.boarding_station(ride))
            .parse()
            .ok()?;
        let departure = DateTime::from_timestamp(unix_minutes * 60, 0)?;
        Some(departure.with_timezone(&time_zone).naive_local())
    }

    /// Returns a ride on one trip and day with its stations, or `None` when the trip does not
    /// run on that day.
    fn fare_sample_ride(
        &self,
        ride: PatternRide,
        trip_offset: u32,
        service_day: u16,
    ) -> Option<FareSampleRide> {
        let route = self.bundle.route(ride.route);
        let trip = BundleTripIndex(route.first_trip_index + trip_offset);
        if !self.bundle.trip_service_days(trip).runs_on(service_day) {
            return None;
        }
        let day_start = u32::from(service_day) * MINUTES_PER_DAY;
        let boarding_times = self.bundle.stop_event(&route, trip_offset, ride.boarding);
        let alighting_times = self.bundle.stop_event(&route, trip_offset, ride.alighting);
        let raptor_ride = RaptorRide {
            raptor_route: ride.route,
            trip,
            service_day,
            boarding_station: self.boarding_station(ride),
            boarding_position: ride.boarding,
            alighting_station: self.bundle.pattern_stop(&route, ride.alighting).station(),
            alighting_position: ride.alighting,
            departure: MinutesSinceBundleStart(day_start + u32::from(boarding_times.departure.0)),
            arrival: MinutesSinceBundleStart(day_start + u32::from(alighting_times.arrival.0)),
        };
        let mut stations = LegPlanStations::default();
        let ride = self.train_ride(&raptor_ride, &mut stations)?;
        Some(FareSampleRide {
            ride,
            stations: stations.table.into_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use btt_geo::TimeZoneFinder;
    use btt_model::GeoCoordinates;
    use btt_timetable::{
        BundleBuilder, LoadedTimetableBundle, ServiceDayBitset, StationInput, TrainLabelInput,
        TripInput, TripStopInput,
    };

    use super::*;
    use crate::pricing::NoPrice;

    /// Returns the first day of the test bundle, a Thursday.
    fn first_day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 1).unwrap()
    }

    /// Returns a router with NS trains over three stations in both directions, at peak time and
    /// off-peak, on every day of eight days. One more train runs outward only, between two other
    /// stations. The times are in UTC, two hours behind the local clock.
    fn router() -> TimetableBundleRouter<NoPrice> {
        let mut builder = BundleBuilder::new(first_day(), 8, 1).unwrap();
        for (name, latitude) in [
            ("A", 52.0),
            ("B", 52.1),
            ("C", 52.2),
            ("D", 52.3),
            ("E", 52.4),
        ] {
            builder
                .add_station(StationInput {
                    name: name.into(),
                    coordinates: GeoCoordinates::from_degrees(latitude, 5.0).unwrap(),
                    time_zone: "Europe/Amsterdam".into(),
                    trainline_station_id: None,
                })
                .unwrap();
        }
        let mut every_day = ServiceDayBitset::default();
        for day in 0..8 {
            every_day.insert(day);
        }
        let mut add_train = |stations: &[u32], departure: u16| {
            builder.add_trip(TripInput {
                stops: stations
                    .iter()
                    .zip((departure..).step_by(10))
                    .map(|(&station, time)| TripStopInput {
                        station: BundleStationIndex(station),
                        arrival: time,
                        departure: time,
                        boarding_allowed: true,
                        alighting_allowed: true,
                    })
                    .collect(),
                service_days: every_day,
                train_label: TrainLabelInput {
                    category: "SPR".into(),
                    number: departure.to_string(),
                    agency: "NS".into(),
                    offers_berths: false,
                },
            });
        };
        for departure in [330, 720] {
            add_train(&[0, 1, 2], departure);
            add_train(&[2, 1, 0], departure);
        }
        add_train(&[3, 4], 330);
        TimetableBundleRouter::from_loaded(
            LoadedTimetableBundle::from_bundle(&builder.build().unwrap()).unwrap(),
            Arc::new(TimeZoneFinder::new()),
            NoPrice,
        )
    }

    /// Returns the station names of a ride in the order of travel.
    fn station_names(sample: &FareSampleRide) -> (&str, &str) {
        let name = |index: btt_model::LegPlanStationIndex| {
            sample.stations[usize::from(index.0)].name.as_str()
        };
        (
            name(sample.ride.boarding_station),
            name(sample.ride.alighting_station),
        )
    }

    /// Returns the sample of a design with the first and the last day of the bundle.
    fn sample(design: FareSampleDesign, per_operator: usize) -> Vec<FareSampleRide> {
        let last_day = first_day() + chrono::Days::new(7);
        router().fare_sample_rides(design, &["ns"], per_operator, &[first_day(), last_day], 1)
    }

    #[test]
    fn station_pairs_are_picked_once_for_both_directions() {
        for (design, expected) in [
            (FareSampleDesign::StationPairs, 4),
            (FareSampleDesign::NeighbouringStations, 3),
        ] {
            let mut pairs: Vec<_> = sample(design, 100)
                .iter()
                .map(|sample| {
                    let (from, to) = station_names(sample);
                    (from.min(to).to_owned(), from.max(to).to_owned())
                })
                .collect();
            pairs.sort();
            pairs.dedup();
            assert_eq!(pairs.len(), expected);
            assert_eq!(sample(design, 100).len(), expected);
        }
        assert_eq!(sample(FareSampleDesign::StationPairs, 2).len(), 2);
    }

    #[test]
    fn an_audit_varies_one_respect_at_a_time() {
        let rides = sample(FareSampleDesign::FareAudit, 100);
        // The pair D and E has no return train, so it is left out.
        assert_eq!(rides.len(), 3 * AUDIT_DEPARTURES.len());
        for route in rides.chunks(AUDIT_DEPARTURES.len()) {
            let (from, to) = station_names(&route[0]);
            assert_eq!(station_names(&route[1]), (from, to));
            assert_eq!(station_names(&route[2]), (from, to));
            assert_eq!(station_names(&route[3]), (to, from));
            let day = |sample: &FareSampleRide| sample.ride.departure_time.0 / 1440;
            assert_eq!(day(&route[0]), day(&route[1]));
            assert_eq!(day(&route[0]) + 7, day(&route[2]));
            assert_eq!(day(&route[0]), day(&route[3]));
            // The trains at noon UTC are the only ones off-peak.
            let off_peak: Vec<bool> = route
                .iter()
                .map(|sample| sample.ride.train_label.number == "720")
                .collect();
            assert_eq!(off_peak, [false, true, false, false]);
        }
    }

    #[test]
    fn random_designs_pick_distinct_rides() {
        for design in [FareSampleDesign::StopPatterns, FareSampleDesign::Trips] {
            assert_eq!(sample(design, 10).len(), 10);
        }
    }

    #[test]
    fn a_design_with_an_unknown_name_is_refused() {
        assert_eq!(
            FareSampleDesign::from_text("fare-audit"),
            Some(FareSampleDesign::FareAudit)
        );
        assert_eq!(FareSampleDesign::from_text("audit"), None);
    }

    #[test]
    fn station_pairs_are_counted_by_operator_and_category() {
        assert_eq!(
            router().station_pair_counts(),
            [StationPairCount {
                operator: "ns".into(),
                category: "SPR".into(),
                pairs: 4,
                neighbouring_pairs: 3,
                departures: 5 * 8,
            }]
        );
    }
}
