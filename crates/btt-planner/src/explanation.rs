//! What a leg plan came from, for problem reports: the candidate stations and every journey
//! the search found, with its cost.

use btt_model::{EuroRange, GeoCoordinates, Journey, LegPlanStation, LegPlanningResult};
use serde::Serialize;
use smol_str::SmolStr;

use crate::scoring::JourneyCostInputs;

/// A leg plan together with what it came from.
#[derive(Debug, Clone, Serialize)]
pub struct LegExplanation {
    /// The plan, as the app received it.
    pub result: LegPlanningResult,
    /// Stations near the departure place the search started from.
    pub departure_candidates: Vec<CandidateExplanation>,
    /// Stations near the arrival place the search could end at.
    pub arrival_candidates: Vec<CandidateExplanation>,
    /// Every journey of the Pareto set in the order the planner ranked them, chosen first.
    pub ranked_journeys: Vec<RankedJourneyExplanation>,
    /// Stations the journeys of `ranked_journeys` refer to.
    pub station_table: Vec<LegPlanStation>,
    /// Whether the first journey is the traveller's pick.
    pub follows_traveller_choice: bool,
}

impl LegExplanation {
    /// Explains a leg whose search never ran, such as one without stations near a place.
    pub fn without_search(result: LegPlanningResult) -> Self {
        Self {
            result,
            departure_candidates: Vec::new(),
            arrival_candidates: Vec::new(),
            ranked_journeys: Vec::new(),
            station_table: Vec::new(),
            follows_traveller_choice: false,
        }
    }
}

/// A station near a place that the search considered.
#[derive(Debug, Clone, Serialize)]
pub struct CandidateExplanation {
    /// Name of the station.
    pub station_name: SmolStr,
    /// Location of the station.
    pub coordinates: GeoCoordinates,
    /// Straight-line distance from the place.
    pub distance_meters: u32,
    /// Estimated minutes between the place and the station.
    pub minutes_to_place: u16,
}

/// A journey of the Pareto set with its cost.
#[derive(Debug, Clone, Serialize)]
pub struct RankedJourneyExplanation {
    /// The journey, with station indices into `LegExplanation::station_table`.
    pub journey: Journey,
    /// The cost the ranking used, lower is better.
    pub cost: u32,
    /// What the cost came from.
    pub cost_inputs: JourneyCostInputs,
    /// The estimated price of the journey's tickets and night accommodation, or `None` when
    /// no price is known for its trains.
    pub price: Option<EuroRange>,
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the explanation of a leg plan, as a problem report contains it.

    use btt_model::{
        GeoCoordinates, Journey, LegPlanningResult, NoJourneyReason, StationWay, TrainLabel,
        TrainRide, UnixTimeMinutes,
    };
    use smallvec::SmallVec;

    use crate::explanation::{CandidateExplanation, LegExplanation, RankedJourneyExplanation};
    use crate::scoring::JourneyCostInputs;

    /// Returns a direct journey of two hours.
    fn direct_journey() -> Journey {
        let way = StationWay {
            duration: btt_model::DurationMinutes::ZERO,
            distance_meters: 0,
            mode: btt_model::WayToStationMode::Walk,
        };
        Journey {
            access: way,
            first_ride: TrainRide {
                boarding_station: btt_model::LegPlanStationIndex(0),
                departure_time: UnixTimeMinutes(29_000_000),
                alighting_station: btt_model::LegPlanStationIndex(1),
                arrival_time: UnixTimeMinutes(29_000_120),
                train_label: TrainLabel {
                    category: "ICE".into(),
                    number: "1".into(),
                    operator: "db-fernverkehr".into(),
                    agency: "DB Fernverkehr AG".into(),
                },
                offers_berths: false,
                intermediate_station_coordinates: SmallVec::new(),
                path_coordinates: Vec::new(),
                layout_links: Vec::new(),
            },
            later_rides: SmallVec::new(),
            arrival_footpath: None,
            egress: way,
            sleeping_ride: None,
            cost_parts: None,
            alternative_kind: None,
        }
    }

    /// The explanation lists the stations that the search considered and every journey with its
    /// cost.
    #[test]
    fn an_explanation_shows_what_the_plan_came_from() {
        let berlin = CandidateExplanation {
            station_name: "Berlin Hbf".into(),
            coordinates: GeoCoordinates::from_degrees(52.525, 13.369).unwrap(),
            distance_meters: 100,
            minutes_to_place: 2,
        };
        let ranked = RankedJourneyExplanation {
            journey: direct_journey(),
            cost: 124,
            cost_inputs: JourneyCostInputs {
                door_to_door_minutes: 124,
                way_to_station_minutes: 4,
                transfer_count: 0,
                minutes_before_arrival_window: 0,
                minutes_after_arrival_window: 0,
                sleeping_minutes: 0,
                night_minutes_awake: 0,
            },
            price: None,
        };
        let explanation = LegExplanation {
            departure_candidates: vec![berlin],
            ranked_journeys: vec![ranked],
            ..LegExplanation::without_search(LegPlanningResult::NoJourneyFound(
                NoJourneyReason::NoConnectionInWindow,
            ))
        };
        let report = serde_json::to_value(&explanation).unwrap();
        assert_eq!(
            report["departure_candidates"][0]["station_name"],
            "Berlin Hbf"
        );
        assert_eq!(report["ranked_journeys"][0]["cost"], 124);
    }

    /// A leg whose search never ran has a result and nothing else to explain.
    #[test]
    fn a_leg_without_a_search_has_only_its_result() {
        let result = LegPlanningResult::NoJourneyFound(NoJourneyReason::BackendUnavailable);
        let explanation = LegExplanation::without_search(result.clone());
        assert_eq!(explanation.result, result);
        assert!(explanation.departure_candidates.is_empty());
        assert!(explanation.arrival_candidates.is_empty());
        assert!(explanation.ranked_journeys.is_empty());
        assert!(explanation.station_table.is_empty());
        assert!(!explanation.follows_traveller_choice);
    }
}
