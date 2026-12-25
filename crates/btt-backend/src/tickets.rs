//! Pricing the tickets of a trip for its first traveller.

use btt_fares::{FareData, PriceBook};
use btt_model::{PassScenario, PassScenarioLeg, TicketLeg, TicketPlan, Traveller, TripPreferences};
use chrono::NaiveDate;

/// Returns the first traveller of a trip that the profiles list. The tickets and passes of a trip
/// are priced for this traveller.
pub fn first_traveller<'a>(
    preferences: &TripPreferences,
    travellers: &'a [Traveller],
) -> Option<&'a Traveller> {
    preferences
        .traveller_ids
        .iter()
        .find_map(|id| travellers.iter().find(|traveller| traveller.id == *id))
}

/// Finds the cheapest tickets for the journeys of a trip's legs, for its first traveller.
pub fn plan_trip_tickets(
    legs: &[TicketLeg],
    preferences: &TripPreferences,
    traveller: Option<&Traveller>,
    today: NaiveDate,
    data: &FareData,
    book: &PriceBook,
) -> TicketPlan {
    let rides = legs
        .iter()
        .flat_map(|leg| {
            btt_ticketing::rides_of_journey(leg.arrival_place_id, &leg.journey, &leg.stations)
        })
        .collect();
    btt_ticketing::plan_tickets(
        &btt_ticketing::TicketRequest {
            rides,
            traveller,
            preferences: &preferences.ticket_preferences,
            today,
        },
        data,
        book,
    )
}

/// Chooses how to cover a trip's legs: single tickets everywhere, and the best one or two passes
/// with the legs that ride on their travel days. The scenarios come sorted, the lowest weighted
/// total first.
pub fn plan_trip_pass_scenarios(
    legs: &[PassScenarioLeg],
    preferences: &TripPreferences,
    traveller: Option<&Traveller>,
    data: &FareData,
) -> Vec<PassScenario> {
    btt_ticketing::pass_scenarios(legs, &data.passes, traveller, preferences.price_weight)
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the tickets and passes of a trip.

    use btt_fares::PriceBook;
    use btt_model::{
        EuroCents, PassDays, PassOptionSummary, PassScenarioLeg, PriceWeight, TicketLeg, Traveller,
        TripPreferences,
    };
    use chrono::NaiveDate;

    use crate::planning_testing::{
        FIRST_DAY, create_trip_to_krakow, load_fare_data, plan_first_leg,
    };
    use crate::tickets::{first_traveller, plan_trip_pass_scenarios, plan_trip_tickets};

    /// Creates a traveller from Austria who was born in 1990.
    fn create_traveller(name: &str) -> Traveller {
        let birth_date = NaiveDate::from_ymd_opt(1990, 1, 1).unwrap();
        Traveller::new(name.into(), birth_date, "AT".into())
    }

    /// The first traveller of a trip that has a profile is the one the prices are for.
    #[test]
    fn prices_are_for_the_first_traveller_with_a_profile() {
        let anna = create_traveller("Anna");
        let bruno = create_traveller("Bruno");
        let deleted = create_traveller("Carla");
        let preferences = TripPreferences {
            traveller_ids: [deleted.id, anna.id, bruno.id].into_iter().collect(),
            ..TripPreferences::default()
        };
        let travellers = [bruno, anna];

        let chosen = first_traveller(&preferences, &travellers);

        assert_eq!(chosen.unwrap().name, "Anna");
    }

    /// A planned leg gets tickets that cover its train.
    #[test]
    fn a_planned_leg_gets_tickets() {
        let trip = create_trip_to_krakow();
        let (arrival_place_id, plan) = plan_first_leg(&trip);
        let leg = TicketLeg {
            arrival_place_id,
            journey: plan.chosen_journey.clone(),
            stations: plan.station_table.to_vec(),
        };
        let data = load_fare_data();
        let book = PriceBook::from_data(&data);
        let traveller = create_traveller("Anna");

        let tickets = plan_trip_tickets(
            &[leg],
            &trip.preferences,
            Some(&traveller),
            FIRST_DAY,
            &data,
            &book,
        );

        assert_eq!(tickets.rides.len(), 1);
        assert_eq!(tickets.traveller_name.as_deref(), Some("Anna"));
        assert!(!tickets.strategies[0].items.is_empty());
    }

    /// A leg that costs much on single tickets gets a scenario with a pass.
    ///
    /// The scenario with single tickets is in the list too, so that the traveller can compare. A
    /// trip gets pass scenarios only when the price has a weight, which it does not by default.
    #[test]
    fn an_expensive_leg_gets_a_pass_scenario() {
        let leg = PassScenarioLeg {
            date: FIRST_DAY,
            single_cost_minutes: 140,
            single_price: Some(EuroCents(100_000)),
            pass_options: vec![PassOptionSummary {
                cost_minutes: 140,
                price_cents: EuroCents(0),
                days: PassDays::new(1).unwrap(),
                first_date: FIRST_DAY,
            }],
        };

        let preferences = TripPreferences {
            price_weight: PriceWeight::BALANCED,
            ..TripPreferences::default()
        };

        let scenarios = plan_trip_pass_scenarios(&[leg], &preferences, None, &load_fare_data());

        assert!(scenarios[0].pass.is_some());
        assert!(scenarios.iter().any(|scenario| scenario.pass.is_none()));
    }
}
