//! Plans the tickets of a trip and prices single journeys with the same rules.
//!
//! `plan_tickets` returns a full ticket plan for a traveller. The functions for journey prices
//! return only a total for an assumed adult in second class, because the planner needs a price
//! for each journey that it compares. Both build an optimizer `Problem`, so a price and a plan
//! for the same rides and the same traveller agree.

use btt_fares::{FareData, PriceBook};
use btt_model::{
    AgeGroup, EuroCents, EuroRange, Journey, LegPlanStation, TicketPlan, TicketPreferences,
    TicketRide, TravelClass, Traveller,
};
use smol_str::SmolStr;

use crate::optimizer::{Problem, Settings};
use crate::rides::{RideInput, pricing_rides_of_journey};

/// What the optimizer needs to know.
pub struct TicketRequest<'a> {
    /// The rides of the trip in travel order.
    pub rides: Vec<RideInput>,
    /// The traveller the tickets are for. `None` assumes an adult in second class.
    pub traveller: Option<&'a Traveller>,
    /// How tickets are chosen.
    pub preferences: &'a TicketPreferences,
    /// Today, which is the purchase date unless the preferences set another.
    pub today: chrono::NaiveDate,
}

/// The share of the adult single ticket price that a child pays. This is an assumption that
/// holds for many operators and not for all, and the plan says so.
const CHILD_PERCENT: u32 = 50;

/// Finds the tickets for a trip.
pub fn plan_tickets(request: &TicketRequest<'_>, data: &FareData, book: &PriceBook) -> TicketPlan {
    let rides: Vec<TicketRide> = request
        .rides
        .iter()
        .map(|ride| TicketRide {
            leg_arrival_place_id: ride.leg_arrival_place_id,
            train_label: ride.train_label.clone(),
            from_name: ride.from_name.clone(),
            to_name: ride.to_name.clone(),
            departure_time: ride.departure_time,
            arrival_time: ride.arrival_time,
            time_zone: ride.time_zone.clone(),
            offers_berths: ride.offers_berths,
            layout_links: ride.layout_links.clone(),
        })
        .collect();
    let mut notes: Vec<SmolStr> = Vec::new();
    let Some(first_ride) = request.rides.first() else {
        notes.push("The trip has no trains yet.".into());
        return TicketPlan {
            rides,
            strategies: Vec::new(),
            traveller_name: request.traveller.map(|traveller| traveller.name.clone()),
            notes,
        };
    };
    let age_group = request.traveller.map_or(AgeGroup::Adult, |traveller| {
        traveller.age_group_on(first_ride.departure_date)
    });
    let single_ticket_percent = match age_group {
        AgeGroup::Infant => {
            notes.push("Children under 4 travel free.".into());
            0
        }
        AgeGroup::Child => {
            notes.push(
                "Single tickets are priced at half the adult price, which not every operator \
                 gives. A child travels free on a pass with a paying adult, and passes are not \
                 compared here."
                    .into(),
            );
            CHILD_PERCENT
        }
        _ => 100,
    };
    if request.preferences.live_prices && first_ride.departure_date < request.today {
        notes.push(
            "The trip starts before today, so booking sites give no live prices for the trains \
             that have left."
                .into(),
        );
    }
    if request.traveller.is_none() {
        notes.push("Add a traveller in Setup. The prices assume one adult in second class.".into());
    }
    let settings = Settings {
        class: request
            .traveller
            .map_or(TravelClass::Second, |traveller| traveller.travel_class),
        age_group,
        residence_country: request
            .traveller
            .map(|traveller| traveller.residence_country.as_str()),
        preferences: request.preferences,
        purchase_date: request
            .preferences
            .assumed_purchase_date
            .unwrap_or(request.today),
        today: request.today,
        single_ticket_percent,
    };
    let problem = Problem::new(&request.rides, data, book, &settings);
    TicketPlan {
        rides,
        strategies: problem.strategies(),
        traveller_name: request.traveller.map(|traveller| traveller.name.clone()),
        notes,
    }
}

/// Returns the estimated price of the single tickets and the night accommodation of a
/// journey, which the planner shows next to the journey's time. The price is what the
/// single-ticket strategy of `plan_tickets` costs for the same rides: the cheapest tickets
/// that cover them and the extra for a berth. It assumes one adult in second class, whose
/// fare is the one the price model predicts. Returns `None` when a train of the journey has
/// no known operator, or when the station table does not hold every station of the journey.
pub fn journey_price(
    journey: &Journey,
    stations: &[LegPlanStation],
    data: &FareData,
    book: &PriceBook,
) -> Option<EuroRange> {
    let ride_count = journey.rides().count();
    let rides = pricing_rides_of_journey(journey, stations);
    if rides.len() != ride_count
        || rides
            .iter()
            .any(|ride| ride.train_label.operator.is_empty())
    {
        return None;
    }
    let preferences = TicketPreferences::default();
    let first_day = rides.first()?.departure_date;
    let settings = Settings {
        class: TravelClass::Second,
        age_group: AgeGroup::Adult,
        residence_country: None,
        preferences: &preferences,
        purchase_date: first_day,
        today: first_day,
        single_ticket_percent: 100,
    };
    Problem::new(&rides, data, book, &settings).rides_price()
}

/// Returns the estimated price of a journey on the travel days of a pass: the fares of the
/// rides the pass does not cover, the reservations of the ones it does, and the night
/// accommodation of a pass holder. It prices with the same rules as `plan_tickets`, so a
/// planned pass price and a ticket plan agree. It assumes one adult in second class and no
/// country of residence, whose rides at home the pass covers only at the ends of the trip.
/// Returns `None` when a train of the journey has no known operator, or when the station
/// table does not hold every station of the journey.
pub fn journey_price_on_pass(
    journey: &Journey,
    stations: &[LegPlanStation],
    data: &FareData,
    book: &PriceBook,
) -> Option<EuroRange> {
    let ride_count = journey.rides().count();
    let rides = pricing_rides_of_journey(journey, stations);
    if rides.len() != ride_count
        || rides
            .iter()
            .any(|ride| ride.train_label.operator.is_empty())
    {
        return None;
    }
    let preferences = TicketPreferences::default();
    let first_day = rides.first()?.departure_date;
    let settings = Settings {
        class: TravelClass::Second,
        age_group: AgeGroup::Adult,
        residence_country: None,
        preferences: &preferences,
        purchase_date: first_day,
        today: first_day,
        single_ticket_percent: 100,
    };
    Problem::new(&rides, data, book, &settings).rides_price_on_pass()
}

/// Returns what a ride of a class costs on the travel days of a pass, in whole euro cents:
/// the median of the fee the pass charges on top, or zero when it charges none. The class
/// knows the country of the boarding station and not the one of the whole ride, so a rule of
/// that country stands in. A class with berths costs its night accommodation fee, because
/// the pass charges that for a night ride. The exact price of a whole journey comes from
/// `journey_price_on_pass`.
pub fn pass_cents_for_class(
    category: &str,
    operator: &str,
    country: Option<&str>,
    offers_berths: bool,
    data: &FareData,
) -> u32 {
    if !data.reservations.pass_accepted(category, operator) {
        return 0;
    }
    let rule = if offers_berths {
        data.reservations.for_ride(country, country, category, true)
    } else {
        data.reservations
            .for_ride(country, country, category, false)
            .filter(|rule| {
                rule.mode
                    .is_charged(TicketPreferences::default().reserve_optional_seats)
            })
    };
    let Some(rule) = rule else {
        return 0;
    };
    let fee = rule.fee(TravelClass::Second);
    EuroCents::from_euro(f64::midpoint(fee.low, fee.high)).0
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `plan_tickets`, from a single ride to a week on a pass, and for the
    //! journey prices that agree with it. The rides are examples that show the pass rules and
    //! the booking sites.

    use btt_fares::PriceBook;
    use btt_model::{StrategyKind, TicketPlan, TicketPreferences, TicketProduct, Traveller};
    use chrono::NaiveDate;

    use crate::rides::RideInput;
    use crate::ticket_planning::{TicketRequest, plan_tickets};
    use crate::ticket_testing::{date, fare_data, ride};

    /// Plans the tickets for rides with the default preferences and 1 July 2026 as today.
    fn plan(rides: Vec<RideInput>, traveller: Option<&Traveller>) -> TicketPlan {
        let data = fare_data();
        let book = PriceBook::from_data(data);
        let preferences = TicketPreferences::default();
        plan_tickets(
            &TicketRequest {
                rides,
                traveller,
                preferences: &preferences,
                today: date(0),
            },
            data,
            &book,
        )
    }

    /// Returns an adult traveller who lives in a country.
    fn adult(residence: &str) -> Traveller {
        Traveller::new(
            "Sam".into(),
            NaiveDate::from_ymd_opt(1990, 1, 1).unwrap(),
            residence.into(),
        )
    }

    /// The cheapest way to make one short trip is one single ticket.
    #[test]
    fn one_short_ride_costs_a_single_ticket() {
        let plan = plan(vec![ride(0, ("AT", "AT"), "RJX", 60.0, false)], None);
        let best = &plan.strategies[0];
        assert_eq!(best.kind, StrategyKind::SingleTickets);
        assert_eq!(best.items.len(), 1);
        assert_eq!(best.covers, vec![vec![0]]);
    }

    /// A pass with a travel day per ride is the cheapest for a week of long rides.
    #[test]
    fn a_week_of_long_rides_is_cheaper_on_a_pass() {
        let rides = (0..7)
            .map(|day| ride(day, ("DE", "DE"), "ICE", 600.0, false))
            .collect();
        let plan = plan(rides, Some(&adult("NL")));
        let best = &plan.strategies[0];
        assert_eq!(best.kind, StrategyKind::Pass);
        let pass = best
            .items
            .iter()
            .find(|item| matches!(item.product, TicketProduct::InterrailPass { .. }))
            .unwrap();
        let TicketProduct::InterrailPass { travel_days, .. } = &pass.product else {
            unreachable!()
        };
        assert_eq!(travel_days.len(), 7);
        // Every ride is covered by the pass.
        assert!(best.covers.iter().all(|cover| cover == &vec![pass.id]));
    }

    /// The pass strategy has a reservation for each train that requires one.
    #[test]
    fn a_mandatory_reservation_adds_to_the_pass_day() {
        let rides = (0..4)
            .map(|day| ride(day, ("FR", "FR"), "TGV INOUI", 700.0, false))
            .collect();
        let plan = plan(rides, Some(&adult("NL")));
        let pass_strategy = plan
            .strategies
            .iter()
            .find(|strategy| strategy.kind == StrategyKind::Pass)
            .unwrap();
        let reservations = pass_strategy
            .items
            .iter()
            .filter(|item| item.product == TicketProduct::Reservation)
            .count();
        assert_eq!(reservations, 4);
    }

    /// Every strategy has a night accommodation item for a night train.
    #[test]
    fn a_night_train_adds_its_accommodation_to_every_strategy() {
        let plan = plan(vec![ride(0, ("AT", "DE"), "NJ", 800.0, true)], None);
        for strategy in &plan.strategies {
            assert!(
                strategy
                    .items
                    .iter()
                    .any(|item| item.product == TicketProduct::NightAccommodation),
                "{}",
                strategy.title
            );
        }
    }

    /// A child pays half the adult price and an infant pays nothing.
    ///
    /// The plan compares no pass for a child, because a child travels free with a paying adult.
    #[test]
    fn a_child_pays_half_and_an_infant_nothing() {
        let rides = vec![ride(0, ("AT", "AT"), "RJX", 300.0, false)];
        let adult_plan = plan(rides.clone(), Some(&adult("AT")));
        let child = Traveller::new(
            "Kid".into(),
            NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            "AT".into(),
        );
        let child_plan = plan(rides.clone(), Some(&child));
        let infant = Traveller::new(
            "Baby".into(),
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            "AT".into(),
        );
        let infant_plan = plan(rides, Some(&infant));
        let single = |plan: &TicketPlan| {
            plan.strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap()
                .total
                .low
                .0
        };
        assert_eq!(single(&child_plan), single(&adult_plan) / 2);
        assert_eq!(single(&infant_plan), 0);
        assert!(
            child_plan
                .strategies
                .iter()
                .all(|strategy| strategy.kind == StrategyKind::SingleTickets)
        );
    }

    /// One ticket covers a run of rides that connect and whose operators sell them together.
    mod ticket_runs {
        use btt_model::{GeoCoordinates, StrategyKind, TicketPlan, TicketProduct, UnixTimeMinutes};

        use super::plan;
        use crate::ticket_testing::ride;

        /// One ticket covers two short rides when that costs less than a ticket for each.
        #[test]
        fn a_through_ticket_beats_two_tickets_by_the_minimum_fare() {
            // Each of two 20 km rides costs the minimum fare or more, so one ticket for 40 km is cheaper.
            let rides = vec![
                ride(0, ("AT", "AT"), "REX", 20.0, false),
                ride(0, ("AT", "AT"), "REX", 20.0, false),
            ];
            let plan = plan(rides, None);
            let single = &plan.strategies[0];
            assert_eq!(single.items.len(), 1);
            assert_eq!(single.items[0].ride_indices, vec![0, 1]);
        }

        /// A ticket never joins an Italo ride with a ride of another operator.
        #[test]
        fn an_italo_ride_gets_a_ticket_of_its_own() {
            let mut italo = ride(0, ("IT", "IT"), "Italo", 570.0, false);
            italo.train_label.operator = "italo".into();
            let mut intercity = ride(0, ("IT", "IT"), "ICN", 900.0, false);
            intercity.train_label.operator = "trenitalia".into();
            let mut regional = ride(0, ("IT", "IT"), "R", 40.0, false);
            regional.train_label.operator = "trenitalia".into();
            let plan = plan(vec![italo, intercity, regional], None);
            let singles = plan
                .strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap();
            let runs: Vec<&[u16]> = singles
                .items
                .iter()
                .filter(|item| item.product == TicketProduct::SingleTicket)
                .map(|item| item.ride_indices.as_slice())
                .collect();
            assert_eq!(runs, [&[0][..], &[1, 2][..]]);
        }

        /// Returns the rides that each single ticket of a plan's single ticket strategy covers.
        fn single_ticket_runs(plan: &TicketPlan) -> Vec<Vec<u16>> {
            plan.strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap()
                .items
                .iter()
                .filter(|item| item.product == TicketProduct::SingleTicket)
                .map(|item| item.ride_indices.clone())
                .collect()
        }

        /// A long wait or a long walk between two rides splits their ticket.
        #[test]
        fn one_ticket_covers_only_rides_that_connect() {
            let leg = |minute: u32, latitude: f64| {
                let mut ride = ride(0, ("CH", "CH"), "IC", 80.0, false);
                ride.departure_time = UnixTimeMinutes(minute);
                ride.arrival_time = UnixTimeMinutes(minute + 60);
                ride.from_coordinates = GeoCoordinates::from_degrees(latitude, 8.0).unwrap();
                ride.to_coordinates = GeoCoordinates::from_degrees(46.0, 8.0).unwrap();
                ride
            };
            // A change at the same station after 20 minutes joins the two rides.
            let changing = plan(vec![leg(480, 47.0), leg(560, 46.0)], None);
            assert_eq!(single_ticket_runs(&changing), [vec![0, 1]]);
            // A stay of six hours splits them.
            let staying = plan(vec![leg(480, 47.0), leg(900, 46.0)], None);
            assert_eq!(single_ticket_runs(&staying), [vec![0], vec![1]]);
            // So does a walk of several kilometres to another station.
            let walking = plan(vec![leg(480, 47.0), leg(560, 46.05)], None);
            assert_eq!(single_ticket_runs(&walking), [vec![0], vec![1]]);
        }
    }

    /// Each ticket links to a site that sells it, which depends on the operator and the
    /// country.
    mod booking_links {
        use btt_model::{EuroCents, GeoCoordinates, SiteSearch};

        use super::plan;
        use crate::ticket_testing::ride;

        /// A Swiss ticket has a link to an SBB search and a request for its live price.
        #[test]
        fn a_swiss_ticket_gets_an_sbb_search_and_a_live_price_request() {
            let mut swiss = ride(0, ("CH", "CH"), "IC", 100.0, false);
            swiss.from_coordinates = GeoCoordinates::from_degrees(47.5474, 7.5896).unwrap();
            swiss.to_coordinates = GeoCoordinates::from_degrees(46.9490, 7.4392).unwrap();
            let plan = plan(vec![swiss], None);
            let item = &plan.strategies[0].items[0];
            let link = item.booking_link.as_ref().unwrap();
            // The booking site's own search form reads the link back to the same stations.
            let search = btt_quotes::sbb::Search::from_link(&link.url).unwrap();
            assert_eq!(search.origin.id, "8500010");
            assert_eq!(search.destination.id, "8507000");
            assert_eq!(search.time.to_string(), "08:00:00");
            let request = item.live_quote_request.as_ref().unwrap();
            assert_eq!(request.booking_link, link.url);
            assert_eq!(request.ride_count, 1);
            // Without a traveller the plan assumes one adult in second class, whose fare the price
            // model learns from.
            let run = request.run.as_ref().unwrap();
            assert_eq!(run.rides.len(), 1);
            assert_eq!(run.rides[0].category, "IC");
            assert_eq!(run.rides[0].distance_metres, 100_000);
            assert_eq!(run.local_departure.to_string(), "2026-07-01 08:00:00");
        }

        /// A German ticket has a link to a DB search with EVA numbers and a live price request.
        #[test]
        fn a_german_ticket_gets_a_db_search_with_eva_numbers_and_a_live_price_request() {
            let mut german = ride(0, ("DE", "DE"), "ICE", 290.0, false);
            german.from_coordinates = GeoCoordinates::from_degrees(52.5256, 13.3696).unwrap();
            german.to_coordinates = GeoCoordinates::from_degrees(53.5527, 10.0069).unwrap();
            let plan = plan(vec![german], None);
            let item = &plan.strategies[0].items[0];
            let link = item.booking_link.as_ref().unwrap();
            assert!(
                link.url
                    .starts_with("https://int.bahn.de/en/buchung/fahrplan/suche#")
            );
            assert!(!link.url.contains(char::is_whitespace), "{}", link.url);
            assert!(
                link.url
                    .contains("&so=Berlin%20Hbf&zo=Hamburg%20Hbf&kl=2&r=13:16:KLASSENLOS:1")
            );
            assert!(
                link.url
                    .contains("&soei=8011160&zoei=8002549&hd=2026-07-01T08:00:00&hza=D")
            );
            assert!(
                link.url
                    .contains("&soid=A%3D1%40O%3DBerlin%20Hbf%40L%3D8011160%40")
            );
            assert_eq!(
                item.live_quote_request.as_ref().unwrap().booking_link,
                link.url
            );
        }

        /// Plans one ride between two positions in a country and returns its booking link and whether
        /// it asks for a live price.
        fn single_ride_link(
            country: &str,
            category: &str,
            from: (f64, f64),
            to: (f64, f64),
        ) -> (String, bool) {
            let mut ride = ride(0, (country, country), category, 200.0, false);
            ride.from_coordinates = GeoCoordinates::from_degrees(from.0, from.1).unwrap();
            ride.to_coordinates = GeoCoordinates::from_degrees(to.0, to.1).unwrap();
            let plan = plan(vec![ride], None);
            let item = &plan.strategies[0].items[0];
            let link = item.booking_link.as_ref().unwrap().url.to_string();
            assert!(!link.contains(char::is_whitespace), "{link}");
            (link, item.live_quote_request.is_some())
        }

        /// The booking site depends on the country of the ride.
        #[test]
        fn each_country_goes_to_its_own_booking_site() {
            let (link, live) = single_ride_link("IT", "FR", (44.4171, 8.9208), (44.5061, 11.3434));
            assert!(link.contains("handoff?action=searchTickets"), "{link}");
            assert!(link.contains(
                "departureStation=Genova+Piazza+Principe&arrivalStation=Bologna+Centrale"
            ));
            assert!(link.contains("departureDate=01-07-2026&departureTime=08%3A00"));
            assert!(live);
            let (link, _) = single_ride_link("AT", "RJX", (47.8116, 16.2343), (46.6156, 14.3136));
            assert!(
                link.contains("stationOrigEva=8100516&stationDestEva=8100085"),
                "{link}"
            );
            assert!(link.contains("outwardDateTime=2026-07-01T08:00"));
            let (link, live) = single_ride_link("PL", "IC", (52.4020, 16.9109), (52.2289, 21.0032));
            assert_eq!(
                link,
                "https://koleo.pl/rozklad-pkp/poznan-glowny/warszawa-centralna/01-07-2026_08:00/all/all"
            );
            assert!(live);
            let (link, _) = single_ride_link("NL", "IC", (52.3791, 4.9003), (51.8418, 5.8517));
            assert!(
                link.contains("travelDate=2026-07-01&fromUicCode=8400058&toUicCode=8400470"),
                "{link}"
            );
        }

        /// A French ticket goes to SBB, and a ride in Luxembourg is free.
        #[test]
        fn a_french_ticket_goes_to_sbb_and_a_luxembourg_ride_is_free() {
            let (link, live) =
                single_ride_link("FR", "TGV INOUI", (48.8443, 2.3744), (45.7606, 4.8594));
            assert!(
                link.contains("stops=Paris+Gare+de+Lyon_I8768600~Lyon+Part-Dieu_I8772319"),
                "{link}"
            );
            assert!(live);
            let mut ride = ride(0, ("LU", "LU"), "RE", 30.0, false);
            ride.from_coordinates = GeoCoordinates::from_degrees(49.6000, 6.1342).unwrap();
            ride.to_coordinates = GeoCoordinates::from_degrees(49.4958, 5.9806).unwrap();
            let plan = plan(vec![ride], None);
            assert_eq!(plan.strategies[0].total.high, EuroCents::ZERO);
        }

        /// Plans one ride between two countries and returns its booking link.
        fn border_ride_link(countries: (&str, &str), from: (f64, f64), to: (f64, f64)) -> String {
            let mut ride = ride(0, countries, "EC", 300.0, false);
            ride.from_coordinates = GeoCoordinates::from_degrees(from.0, from.1).unwrap();
            ride.to_coordinates = GeoCoordinates::from_degrees(to.0, to.1).unwrap();
            let plan = plan(vec![ride], None);
            plan.strategies[0].items[0]
                .booking_link
                .as_ref()
                .unwrap()
                .url
                .to_string()
        }

        /// A ticket across a border goes to the site of its departure country.
        #[test]
        fn a_ticket_across_a_border_goes_to_the_site_of_its_departure_country() {
            let zurich = (47.3782, 8.5392);
            let rogoredo = (45.4337, 9.2390);
            let link = border_ride_link(("CH", "IT"), zurich, rogoredo);
            assert!(
                link.contains("stops=Z%C3%BCrich+HB_I8503000~Milano+Rogoredo_I8301820"),
                "{link}"
            );
            let link = border_ride_link(("IT", "CH"), rogoredo, zurich);
            assert!(link.contains("arrivalStation=Z%C3%BCrich+HB"), "{link}");
            let link = border_ride_link(("AT", "DE"), (48.1851, 16.3780), (48.1402, 11.5600));
            assert!(link.starts_with("https://shop.oebbtickets.at/"), "{link}");
            // No site of Sweden is known, so DB gets the ticket.
            let link = border_ride_link(("SE", "DE"), (59.3300, 18.0576), (53.5527, 10.0069));
            assert!(link.starts_with("https://int.bahn.de/"), "{link}");
        }

        /// An Italo ticket links to the Italo site with the station codes of that site.
        #[test]
        fn an_italo_ticket_links_to_the_italo_site_with_station_codes() {
            let mut italo = ride(0, ("IT", "IT"), "Italo", 570.0, false);
            italo.from_coordinates = GeoCoordinates::from_degrees(45.4339, 9.2391).unwrap();
            italo.to_coordinates = GeoCoordinates::from_degrees(41.9006, 12.5020).unwrap();
            let plan = plan(vec![italo], None);
            let link = plan.strategies[0].items[0].booking_link.as_ref().unwrap();
            assert!(link.url.starts_with("https://biglietti.italotreno.com/"));
            assert!(link.url.contains("osc=RG_&dsc=RMT&jt=single&od=01/07/2026"));
        }

        /// Plans one ride of an operator and returns its booking link and the search for its live
        /// price.
        fn site_ride(
            countries: (&str, &str),
            operator: &str,
            from: (f64, f64),
            to: (f64, f64),
        ) -> (String, Option<SiteSearch>) {
            let mut ride = ride(0, countries, "IC", 300.0, false);
            ride.train_label.operator = operator.into();
            ride.from_coordinates = GeoCoordinates::from_degrees(from.0, from.1).unwrap();
            ride.to_coordinates = GeoCoordinates::from_degrees(to.0, to.1).unwrap();
            let plan = plan(vec![ride], None);
            let item = &plan.strategies[0].items[0];
            (
                item.booking_link.as_ref().unwrap().url.to_string(),
                item.live_quote_request
                    .as_ref()
                    .and_then(|request| request.site_search.clone()),
            )
        }

        /// An operator that sells its own trains gets a link to its own site.
        #[test]
        fn operators_that_sell_their_own_trains_get_their_own_site() {
            let (link, search) = site_ride(
                ("SE", "DE"),
                "snalltaget",
                (59.3301, 18.0582),
                (52.5256, 13.3696),
            );
            assert_eq!(link, "https://www.snalltaget.se/en");
            assert_eq!(search.unwrap().destination_code, "Berlin");
            let (link, search) = site_ride(
                ("GB", "FR"),
                "eurostar",
                (51.5319, -0.1264),
                (48.8802, 2.3552),
            );
            assert!(
                link.contains("origin=7015400&destination=8727100"),
                "{link}"
            );
            assert!(search.is_some());
            let (link, search) =
                site_ride(("IT", "IT"), "italo", (45.4339, 9.2391), (41.9006, 12.5020));
            assert!(
                link.starts_with("https://biglietti.italotreno.com/"),
                "{link}"
            );
            assert_eq!(search.unwrap().origin_code, "RG_");
        }

        /// The live price request contains the search that the booking link cannot contain.
        #[test]
        fn sites_without_a_search_link_get_the_search_in_the_request() {
            let (link, search) =
                site_ride(("DK", "DK"), "dsb", (55.6727, 12.5646), (55.4018, 10.3860));
            assert_eq!(link, "https://www.dsb.dk/en/");
            let search = search.unwrap();
            assert_eq!(search.origin_code, "8600626");
            assert_eq!(search.destination_code, "8600512");
            assert_eq!(search.local_departure, "2026-07-01T08:00");
            let (link, search) =
                site_ride(("SE", "SE"), "sj", (59.3301, 18.0582), (57.7089, 11.9735));
            assert_eq!(link, "https://www.sj.se/en");
            assert_eq!(search.unwrap().destination_code, "740000002");
            let (link, search) =
                site_ride(("ES", "ES"), "renfe", (40.4060, -3.6898), (41.3789, 2.1404));
            assert!(link.contains("cdgoOrigen=0071%2C60000%2C60000"), "{link}");
            assert!(!link.contains(char::is_whitespace), "{link}");
            assert_eq!(search.unwrap().destination_code, "71801");
        }

        /// A RegioJet ticket has a search with the station codes of RegioJet.
        #[test]
        fn a_regiojet_ticket_gets_a_search_on_regiojet() {
            let (link, search) = site_ride(
                ("CZ", "CZ"),
                "regiojet",
                (50.0829, 14.4356),
                (49.1909, 16.6125),
            );
            assert_eq!(link, "https://regiojet.com/");
            let search = search.unwrap();
            assert_eq!(search.origin_code, "372825000");
            assert_eq!(search.destination_code, "3088864001");
        }

        /// An Iryo ticket goes to SBB.
        #[test]
        fn an_iryo_ticket_goes_to_sbb() {
            let (link, _) = site_ride(("ES", "ES"), "iryo", (40.4060, -3.6898), (41.3789, 2.1404));
            assert!(link.starts_with("https://www.sbb.ch/en?stops="), "{link}");
            assert!(link.contains("_I7171801"), "{link}");
        }

        /// A Westbahn ticket links to the shop of the operator and has no live price request.
        #[test]
        fn operators_without_a_readable_site_get_their_shop_and_no_live_price() {
            let mut westbahn = ride(0, ("AT", "AT"), "WB", 300.0, false);
            westbahn.train_label.operator = "westbahn".into();
            westbahn.from_coordinates = GeoCoordinates::from_degrees(48.1851, 16.3780).unwrap();
            westbahn.to_coordinates = GeoCoordinates::from_degrees(47.8131, 13.0458).unwrap();
            let plan = plan(vec![westbahn], None);
            let item = &plan.strategies[0].items[0];
            assert_eq!(
                item.booking_link.as_ref().unwrap().url,
                "https://westbahn.at/en/"
            );
            assert!(item.live_quote_request.is_none());
        }
    }

    /// The operator of a night train decides which items have a live price request.
    mod night_trains {
        use btt_model::{EuroCents, GeoCoordinates, StrategyKind, TicketProduct};

        use super::plan;
        use crate::ticket_testing::ride;

        /// The accommodation of a Nightjet has a request for its live price at the ÖBB shop.
        #[test]
        fn the_accommodation_of_a_night_train_asks_the_obb_shop_for_its_live_price() {
            let mut night = ride(0, ("AT", "CH"), "NJ", 770.0, true);
            night.train_label.number = "466".into();
            night.train_label.operator = "oebb".into();
            night.from_coordinates = GeoCoordinates::from_degrees(48.18492, 16.37586).unwrap();
            night.to_coordinates = GeoCoordinates::from_degrees(47.37819, 8.53920).unwrap();
            let plan = plan(vec![night], None);
            let singles = plan
                .strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap();
            let item = singles
                .items
                .iter()
                .find(|item| item.product == TicketProduct::NightAccommodation)
                .unwrap();
            let link = item.booking_link.as_ref().unwrap();
            assert!(
                link.url.starts_with("https://shop.oebbtickets.at/"),
                "{link:?}"
            );
            assert!(link.url.contains("stationOrigEva=1290401"), "{link:?}");
            let request = item.live_quote_request.as_ref().unwrap();
            let accommodation = request.accommodation.as_ref().unwrap();
            assert_eq!(accommodation.train, "NJ 466");
            // Without a pass the ticket holds a seat, and the accommodation is the extra over it.
            assert!(!accommodation.with_pass);
            // The request holds the usual price of a seat, for a train that sells no seats.
            let seat = accommodation.seat_estimate.unwrap();
            assert!((2_000..6_000).contains(&seat.0), "{seat:?}");
            // The request is for the accommodation, so the price model has no run to learn from.
            assert!(request.run.is_none());
            // A night train that the shop does not sell gets no request.
            let mut other = ride(0, ("FR", "FR"), "INTERCITÉS de nuit", 700.0, true);
            other.train_label.number = "5791".into();
            let plan = self::plan(vec![other], None);
            assert!(
                plan.strategies
                    .iter()
                    .flat_map(|strategy| &strategy.items)
                    .filter(|item| item.product == TicketProduct::NightAccommodation)
                    .all(|item| item.live_quote_request.is_none())
            );
        }

        /// A European Sleeper ticket includes the bed, so its accommodation has no live price request.
        #[test]
        fn a_european_sleeper_ride_asks_its_booking_service_for_the_ticket_and_the_accommodation() {
            let mut night = ride(0, ("NL", "DE"), "ES", 650.0, true);
            night.train_label.number = "453".into();
            night.train_label.operator = "european-sleeper".into();
            night.from_coordinates = GeoCoordinates::from_degrees(52.37919, 4.89943).unwrap();
            night.to_coordinates = GeoCoordinates::from_degrees(52.52559, 13.36955).unwrap();
            let plan = plan(vec![night], None);
            let singles = plan
                .strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap();
            let ticket = singles
                .items
                .iter()
                .find(|item| item.product == TicketProduct::SingleTicket)
                .unwrap();
            let request = ticket.live_quote_request.as_ref().unwrap();
            assert!(
                request
                    .booking_link
                    .starts_with("https://booking.europeansleeper.eu/"),
                "{request:?}"
            );
            let search = request.site_search.as_ref().unwrap();
            assert_eq!(search.origin_code, "8400058");
            assert_eq!(search.destination_code, "8010100");
            // The ticket is priced from the offers of the operator, not from the distance.
            assert_eq!(ticket.price.source.name, "European Sleeper offers");
            // The ticket holds the bed, so the accommodation costs nothing and has no live price.
            assert!(ticket.price.source.note.contains("a bed"));
            let accommodation = singles
                .items
                .iter()
                .find(|item| item.product == TicketProduct::NightAccommodation)
                .unwrap();
            assert_eq!(accommodation.price.high, EuroCents(0));
            assert!(accommodation.live_quote_request.is_none());
        }

        /// A European Sleeper search uses the nearest station that the operator sells.
        #[test]
        fn a_european_sleeper_ride_to_a_station_it_does_not_sell_searches_the_nearest_one() {
            let mut night = ride(0, ("NL", "DE"), "ES", 650.0, true);
            night.train_label.number = "453".into();
            night.train_label.operator = "european-sleeper".into();
            night.from_coordinates = GeoCoordinates::from_degrees(52.37919, 4.89943).unwrap();
            // Berlin Gesundbrunnen lies about 3 km from Berlin Hbf, the nearest station of the service.
            night.to_coordinates = GeoCoordinates::from_degrees(52.5489, 13.3883).unwrap();
            let plan = plan(vec![night], None);
            let ticket = plan
                .strategies
                .iter()
                .flat_map(|strategy| &strategy.items)
                .find(|item| item.product == TicketProduct::SingleTicket)
                .unwrap();
            let search = ticket
                .live_quote_request
                .as_ref()
                .and_then(|request| request.site_search.as_ref())
                .unwrap();
            assert_eq!(search.origin_code, "8400058");
            assert_eq!(search.destination_code, "8010100");
        }
    }

    /// The planner shows a price for a journey, on single tickets or on a pass, that agrees with
    /// the ticket plan.
    mod journey_prices {
        use std::num::NonZeroU32;

        use btt_fares::PriceBook;
        use btt_model::{
            DurationMinutes, GeoCoordinates, Journey, LegPlanStation, LegPlanStationIndex,
            StationWay, StrategyKind, TicketProduct, TrainLabel, TrainRide, TransferAndRide,
            TripPlaceId, UnixTimeMinutes, WayToStationMode,
        };
        use smallvec::SmallVec;

        use super::plan;
        use crate::rides::rides_of_journey;
        use crate::ticket_planning::{journey_price, journey_price_on_pass, pass_cents_for_class};
        use crate::ticket_testing::{date, fare_data, middle_total};

        /// Builds a journey of two connected rides of one day, with the stations it refers to.
        fn connected_journey(
            operator: &str,
            category: &str,
            offers_berths: bool,
        ) -> (Journey, Vec<LegPlanStation>) {
            let station = |name: &str, longitude: f64| LegPlanStation {
                name: name.into(),
                coordinates: GeoCoordinates::from_degrees(52.0, longitude).unwrap(),
                time_zone: "Europe/Berlin".into(),
            };
            let stations = vec![
                station("First", 13.0),
                station("Middle", 13.4),
                station("Last", 13.8),
            ];
            // The rides leave Berlin two hours after the UTC clock, in summer.
            let departure_at = |hour: u32| {
                let utc_minutes = u32::try_from(
                    date(0)
                        .and_hms_opt(hour, 0, 0)
                        .unwrap()
                        .and_utc()
                        .timestamp()
                        / 60,
                )
                .unwrap();
                UnixTimeMinutes(utc_minutes - 120)
            };
            let ride = |from: u8, to: u8, hour: u32| TrainRide {
                boarding_station: LegPlanStationIndex(from),
                departure_time: departure_at(hour),
                alighting_station: LegPlanStationIndex(to),
                arrival_time: UnixTimeMinutes(departure_at(hour).0 + 60),
                train_label: TrainLabel {
                    category: category.into(),
                    number: "100".into(),
                    operator: operator.into(),
                    agency: "DB Fernverkehr AG".into(),
                },
                offers_berths,
                intermediate_station_coordinates: SmallVec::new(),
                path_coordinates: vec![stations[usize::from(from)].coordinates],
                layout_links: Vec::new(),
            };
            let journey = Journey {
                access: station_way(),
                first_ride: ride(0, 1, 8),
                later_rides: smallvec::smallvec![TransferAndRide {
                    transfer_duration: DurationMinutes(15),
                    ride: ride(1, 2, 10),
                }],
                arrival_footpath: None,
                egress: station_way(),
                sleeping_ride: None,
                cost_parts: None,
                alternative_kind: None,
            };
            (journey, stations)
        }

        /// A way between a place and a station of no length.
        fn station_way() -> StationWay {
            StationWay {
                duration: DurationMinutes(0),
                distance_meters: 0,
                mode: WayToStationMode::Walk,
            }
        }

        /// The price of a journey equals the total of its single tickets in the ticket plan.
        #[test]
        fn the_journey_price_is_what_the_tickets_cost() {
            let (journey, stations) = connected_journey("db-fernverkehr", "ICE", false);
            let data = fare_data();
            let book = PriceBook::from_data(data);
            let price = journey_price(&journey, &stations, data, &book).unwrap();
            let rides = rides_of_journey(TripPlaceId(NonZeroU32::MIN), &journey, &stations);
            let plan = plan(rides, None);
            let singles = plan
                .strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap();
            assert_eq!(price.low(), singles.total.low);
            assert_eq!(price.high(), singles.total.high);
            assert_eq!(
                price.median().0,
                u32::try_from(middle_total(singles)).unwrap()
            );
        }

        /// The price of a journey includes the accommodation of its night train.
        #[test]
        fn the_journey_price_counts_the_night_accommodation() {
            let (journey, stations) = connected_journey("oebb", "NJ", true);
            let data = fare_data();
            let book = PriceBook::from_data(data);
            let price = journey_price(&journey, &stations, data, &book).unwrap();
            let rides = rides_of_journey(TripPlaceId(NonZeroU32::MIN), &journey, &stations);
            let plan = plan(rides, None);
            let singles = plan
                .strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
                .unwrap();
            assert!(
                singles
                    .items
                    .iter()
                    .any(|item| item.product == TicketProduct::NightAccommodation),
                "the night train has accommodation in the plan"
            );
            assert_eq!(
                price.median().0,
                u32::try_from(middle_total(singles)).unwrap()
            );
        }

        /// On a pass, the price of a night journey equals what the pass plan adds to the pass.
        #[test]
        fn the_journey_price_on_a_pass_is_what_the_pass_does_not_cover() {
            let (journey, stations) = connected_journey("oebb", "NJ", true);
            let data = fare_data();
            let book = PriceBook::from_data(data);
            let on_pass = journey_price_on_pass(&journey, &stations, data, &book).unwrap();
            let rides = rides_of_journey(TripPlaceId(NonZeroU32::MIN), &journey, &stations);
            let plan = plan(rides, None);
            let pass_strategy = plan
                .strategies
                .iter()
                .find(|strategy| strategy.kind == StrategyKind::Pass)
                .unwrap();
            let extras: u32 = pass_strategy
                .items
                .iter()
                .filter(|item| !matches!(item.product, TicketProduct::InterrailPass { .. }))
                .map(|item| item.price.middle().0)
                .sum();
            assert!(extras > 0);
            assert_eq!(on_pass.median().0, extras);
        }

        /// A pass holder pays a fee on top of the pass for some classes of train only.
        ///
        /// A class with a mandatory reservation or with berths has a fee. A class with an
        /// optional reservation has none, and a train that the pass does not cover also gives
        /// zero.
        #[test]
        fn a_pass_pays_a_fee_for_some_classes_of_train() {
            let data = fare_data();
            let fee = |category, operator, country, offers_berths| {
                pass_cents_for_class(category, operator, Some(country), offers_berths, data)
            };
            assert_eq!(fee("TGV INOUI", "sncf", "FR", false), 1_500);
            assert_eq!(fee("ICE", "db-fernverkehr", "DE", false), 0);
            assert!(fee("NJ", "oebb", "AT", true) > 0);
            assert_eq!(fee("FLX", "flixtrain", "DE", false), 0);
        }

        /// A journey has no price when the operator of a train is unknown.
        #[test]
        fn a_journey_with_no_known_operator_gets_no_price() {
            let (journey, stations) = connected_journey("", "ICE", false);
            let data = fare_data();
            let book = PriceBook::from_data(data);
            assert!(journey_price(&journey, &stations, data, &book).is_none());
            assert!(journey_price_on_pass(&journey, &stations, data, &book).is_none());
        }
    }

    /// A ticket that has a booking link can still have no live price request.
    mod absent_live_prices {
        use btt_fares::PriceBook;
        use btt_model::{GeoCoordinates, TicketPreferences};

        use crate::ticket_planning::{TicketRequest, plan_tickets};
        use crate::ticket_testing::{date, fare_data, ride};

        /// No ticket has a live price request when the preferences turn live prices off.
        #[test]
        fn live_prices_off_asks_for_no_live_price() {
            let mut swiss = ride(0, ("CH", "CH"), "IC", 100.0, false);
            swiss.from_coordinates = GeoCoordinates::from_degrees(47.5474, 7.5896).unwrap();
            swiss.to_coordinates = GeoCoordinates::from_degrees(46.9490, 7.4392).unwrap();
            let data = fare_data();
            let book = PriceBook::from_data(data);
            let preferences = TicketPreferences {
                live_prices: false,
                ..TicketPreferences::default()
            };
            let plan = plan_tickets(
                &TicketRequest {
                    rides: vec![swiss],
                    traveller: None,
                    preferences: &preferences,
                    today: date(0),
                },
                data,
                &book,
            );
            assert!(plan.strategies[0].items[0].live_quote_request.is_none());
        }

        /// A train that has left has no live price request, and a note says why.
        #[test]
        fn trains_that_have_left_get_no_live_price_request() {
            let mut swiss = ride(0, ("CH", "CH"), "IC", 100.0, false);
            swiss.from_coordinates = GeoCoordinates::from_degrees(47.5474, 7.5896).unwrap();
            swiss.to_coordinates = GeoCoordinates::from_degrees(46.9490, 7.4392).unwrap();
            let data = fare_data();
            let book = PriceBook::from_data(data);
            let preferences = TicketPreferences::default();
            let plan = plan_tickets(
                &TicketRequest {
                    rides: vec![swiss],
                    traveller: None,
                    preferences: &preferences,
                    today: date(1),
                },
                data,
                &book,
            );
            assert!(plan.strategies[0].items[0].live_quote_request.is_none());
            assert!(plan.notes.iter().any(|note| note.contains("before today")));
        }
    }
}
