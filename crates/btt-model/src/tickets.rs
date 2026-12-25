//! The tickets a trip needs, as the optimizer reports them.

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use specta::Type;

use crate::itinerary::TripPlaceId;
use crate::money::EuroCents;
use crate::pass_days::PassDays;
use crate::plan::{LayoutLink, TrainLabel};
use crate::time::UnixTimeMinutes;
use crate::trip::TravelClass;

/// The tickets a trip needs for one traveller.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct TicketPlan {
    /// The trains of the trip in travel order.
    pub rides: Vec<TicketRide>,
    /// The ways to cover them, the cheapest at the middle of the ranges first.
    pub strategies: Vec<TicketStrategy>,
    /// Name of the traveller the plan is for, or `None` when the plan assumes an adult.
    pub traveller_name: Option<SmolStr>,
    /// Remarks about the plan as a whole, such as an assumed traveller.
    pub notes: Vec<SmolStr>,
}

/// A way to cover every ride of the trip.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct TicketStrategy {
    /// What the strategy is.
    pub kind: StrategyKind,
    /// Short name for the comparison.
    pub title: SmolStr,
    /// The tickets to buy.
    pub items: Vec<TicketItem>,
    /// What the strategy costs in all.
    pub total: PriceTotal,
    /// For each ride of `TicketPlan::rides`, the ids of the tickets that cover it.
    pub covers: Vec<Vec<u16>>,
    /// Things the traveller should know, such as rides that no ticket was priced for.
    pub notes: Vec<SmolStr>,
}

/// What a strategy is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub enum StrategyKind {
    /// Single tickets for every ride.
    SingleTickets,
    /// An Interrail pass for the days where it pays, with single tickets for the other rides.
    Pass,
}

/// One ticket to buy.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct TicketItem {
    /// Identifies the ticket within its strategy, and is what a ride's cover refers to.
    pub id: u16,
    /// What the ticket is.
    pub product: TicketProduct,
    /// Short name, such as "Interrail Global Pass, 7 days in 1 month, 2nd class, adult".
    pub title: SmolStr,
    /// What the ticket covers, in words.
    pub detail: SmolStr,
    /// Indices into `TicketPlan::rides` of the rides the ticket covers.
    pub ride_indices: Vec<u16>,
    /// What the ticket costs.
    pub price: Price,
    /// Where to buy it.
    pub booking_link: Option<BookingLink>,
    /// What to ask a booking site for the price of this ticket, if a site can tell it.
    pub live_quote_request: Option<LiveQuoteRequest>,
}

/// What a ticket is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub enum TicketProduct {
    /// A ticket for one train or a run of trains on one day.
    SingleTicket,
    /// An Interrail pass.
    InterrailPass {
        /// The `id` of the pass in the price list.
        pass_id: SmolStr,
        /// The first day of validity.
        first_valid_date: NaiveDate,
        /// The days the pass is used on. For a continuous pass, every day of validity.
        travel_days: Vec<NaiveDate>,
    },
    /// A seat reservation for a train that a pass covers.
    Reservation,
    /// Berth or sleeper accommodation on a night train.
    NightAccommodation,
}

/// A train of the trip as the tickets screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct TicketRide {
    /// The place the leg of the ride arrives at.
    pub leg_arrival_place_id: TripPlaceId,
    /// How the train is shown.
    pub train_label: TrainLabel,
    /// Name of the station where the traveller boards.
    pub from_name: SmolStr,
    /// Name of the station where the traveller leaves the train.
    pub to_name: SmolStr,
    /// Departure.
    pub departure_time: UnixTimeMinutes,
    /// Arrival.
    pub arrival_time: UnixTimeMinutes,
    /// IANA time zone of the boarding station.
    pub time_zone: SmolStr,
    /// Whether the train has berths.
    pub offers_berths: bool,
    /// Pages that show the layout of the train, the best first.
    #[serde(default)]
    pub layout_links: Vec<LayoutLink>,
}

/// The chosen journey of one leg, as the frontend hands it over to price the trip.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct TicketLeg {
    /// The place the leg arrives at.
    pub arrival_place_id: TripPlaceId,
    /// The journey the traveller rides.
    pub journey: crate::plan::Journey,
    /// The stations the journey's rides refer to.
    pub stations: Vec<crate::plan::LegPlanStation>,
}

/// A price with the confidence in it and its source.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct Price {
    /// The lowest price the source allows. Equal to `high` for a formula.
    pub low: EuroCents,
    /// The highest price the source allows.
    pub high: EuroCents,
    /// How sure the price is.
    pub kind: PriceKind,
    /// Where the price comes from.
    pub source: PriceSource,
    /// The price in the currency the source gave it in, when that is not the euro.
    #[serde(default)]
    pub original: Option<ForeignAmount>,
}

impl Price {
    /// Returns the price the optimizer decides with, which is the middle of the range.
    pub fn middle(&self) -> EuroCents {
        EuroCents(self.low.0.midpoint(self.high.0))
    }
}

/// How sure a price is, from the most to the least. The order is the order of confidence, so the
/// lowest confidence of several prices is their maximum.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type,
)]
pub enum PriceKind {
    /// A published price list or a function of the distance. It is exact for the fare it names.
    Formula,
    /// A quote from an operator's interface for a train and a date.
    Live,
    /// A rough estimate with a lowest and a highest price.
    Range,
}

/// Where a price comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PriceSource {
    /// Name of the source, such as "Interrail price list".
    pub name: SmolStr,
    /// What the source says about how the price was found, for the tooltip.
    pub note: SmolStr,
    /// The day the source was valid or fetched.
    pub as_of: Option<NaiveDate>,
    /// A page where the traveller can check the price.
    pub page: Option<SmolStr>,
}

/// An amount in a currency other than the euro.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ForeignAmount {
    /// The amount in hundredths of the currency, such as 5000 for 50 francs.
    pub hundredths: u32,
    /// ISO code of the currency, such as `CHF`.
    pub currency: SmolStr,
}

/// A sum of prices with the lowest confidence among its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PriceTotal {
    /// The sum of the lowest prices.
    pub low: EuroCents,
    /// The sum of the highest prices.
    pub high: EuroCents,
    /// The lowest confidence of any part.
    pub kind: PriceKind,
}

/// A link to the place where a ticket is bought.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct BookingLink {
    /// Text of the link, such as "Open the Deutsche Bahn shop".
    pub label: SmolStr,
    /// Address of the page.
    pub url: SmolStr,
    /// What the link leads to.
    pub kind: BookingLinkKind,
}

/// Where a link leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub enum BookingLinkKind {
    /// The shop of the operator, where the traveller starts a search.
    Search,
    /// The page that sells the product.
    Product,
}

/// A request for the live price of a ticket on the booking site that sells it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct LiveQuoteRequest {
    /// The booking link of the ticket, which names the site and the search.
    pub booking_link: SmolStr,
    /// Departure of the first train the ticket covers, which picks the trip from the answer.
    pub first_departure_time: UnixTimeMinutes,
    /// Number of trains the ticket covers.
    pub ride_count: u8,
    /// The trains the ticket covers as category and number, such as `ICE 848`, in order. A site
    /// that lists connections matches the trip by them, because it can differ from the timetable
    /// on a city train at the start or the end.
    #[serde(default)]
    pub train_labels: Vec<SmolStr>,
    /// Class the price is asked for.
    pub travel_class: TravelClass,
    /// The search to run on the booking site, for a site whose booking link does not name it.
    #[serde(default)]
    pub site_search: Option<SiteSearch>,
    /// The run of trains the ticket covers, so the price model can learn from the live price.
    /// `None` for a ticket that is not for one adult in second class, whose price the model
    /// does not predict.
    #[serde(default)]
    pub run: Option<RunDescription>,
    /// Ask the booking site again, whatever it answered to an earlier lookup of this ticket.
    #[serde(default)]
    pub refresh: bool,
    /// Set when the request is for the accommodation of a night train and not for a ticket.
    #[serde(default)]
    pub accommodation: Option<AccommodationRequest>,
}

/// A request for the live price of the accommodation of a night train.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct AccommodationRequest {
    /// The train as the shop names it, such as `NJ 466`.
    pub train: SmolStr,
    /// Whether the traveller has a pass, who pays the accommodation with its reservation. Without
    /// one, the ticket holds a seat and the accommodation is the extra over it.
    pub with_pass: bool,
    /// The estimated price of a seat on the train. A train that sells no seat sells its beds at the
    /// price of the whole ticket, so the lookup subtracts this from a bed price to get the extra
    /// over the seat that the ticket item already holds.
    #[serde(default)]
    pub seat_estimate: Option<EuroCents>,
}

/// A search on a booking site whose booking link opens its start page.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct SiteSearch {
    /// Code of the first station on the site.
    pub origin_code: SmolStr,
    /// Code of the last station on the site.
    pub destination_code: SmolStr,
    /// Departure of the first train on the local clock of its station, as `YYYY-MM-DDTHH:MM`.
    pub local_departure: SmolStr,
}

/// The run of trains that one ticket covers, as the price model reads it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct RunDescription {
    /// Name of the station where the run starts.
    pub from_station: SmolStr,
    /// Name of the station where the run ends.
    pub to_station: SmolStr,
    /// Departure of the first train on the local clock of its station.
    pub local_departure: NaiveDateTime,
    /// The trains of the run in order.
    pub rides: Vec<RideDescription>,
}

/// One train of a run, as the price model reads it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct RideDescription {
    /// The operator as the app names it, such as `db-fernverkehr`. Empty when not known.
    pub operator: SmolStr,
    /// Category of the train, such as "ICE".
    pub category: SmolStr,
    /// Country of the boarding station as a two-letter code, if known.
    pub from_country: Option<SmolStr>,
    /// Country of the alighting station, if known.
    pub to_country: Option<SmolStr>,
    /// Length of the ride along its line, in metres.
    pub distance_metres: u32,
    /// Whether the train has couchettes or sleepers.
    pub offers_berths: bool,
    /// The train as category and number, such as `ICE 848`. Empty in prices saved before the app
    /// kept it.
    #[serde(default)]
    pub train: SmolStr,
}

/// The answer of a booking site about a ticket.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub enum LiveQuote {
    /// The site sells the ticket at this price.
    Priced(Price),
    /// The site shows the trip and sells no ticket for it, such as a train whose sale has not
    /// opened or that is sold out.
    Unavailable,
    /// The site has no trip with the planned trains, and sells a similar one at this price.
    Similar(SimilarTrip),
}

/// A trip that a booking site sells and that is like the planned one, but not the same.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct SimilarTrip {
    /// The price of the similar trip.
    pub price: Price,
    /// The trains of the similar trip as the site names them, such as `ICE 848`.
    pub trains: Vec<String>,
    /// Departure of the first train of the similar trip.
    pub first_departure_time: UnixTimeMinutes,
}

/// A live price of a ticket, kept so the price model can learn from it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PriceObservation {
    /// The run the ticket covers.
    pub run: RunDescription,
    /// The lowest price for one adult in second class.
    pub price: EuroCents,
    /// The price in the currency of the booking site, when that is not the euro.
    pub original: Option<ForeignAmount>,
    /// The day the price was looked up.
    pub looked_up_on: NaiveDate,
    /// Name of the source, such as "DB booking site".
    pub source: SmolStr,
}

/// One way of covering the whole trip: single tickets everywhere, or a pass with the legs that
/// ride on its travel days.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PassScenario {
    /// The pass, or `None` when every leg takes single tickets.
    pub pass: Option<ScenarioPass>,
    /// For each leg in the order the request gave them, the pass option it takes as an index
    /// into its pass options, or `None` when it takes single tickets.
    pub pass_option_of_leg: Vec<Option<u8>>,
    /// The total cost of the journeys in minutes of train travel.
    pub minutes: u32,
    /// The total price of the tickets, the pass included. The median of the estimates.
    pub price: EuroCents,
}

/// The pass of a scenario and its window of validity.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct ScenarioPass {
    /// The pass's name, such as "Interrail Global Pass, 4 days in 1 month".
    pub name: SmolStr,
    /// The first day of validity.
    pub first_valid_date: NaiveDate,
    /// The last day of validity.
    pub last_valid_date: NaiveDate,
    /// The price of the pass for the traveller.
    pub price: EuroCents,
}

/// One leg of a trip as the choice of a pass sees it: the journey it takes on single tickets
/// and its best journeys on the travel days of a pass.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PassScenarioLeg {
    /// The leg's departure date.
    pub date: NaiveDate,
    /// The cost of the journey the leg takes on single tickets, in minutes of train travel,
    /// without the price.
    pub single_cost_minutes: u32,
    /// The median price of that journey's tickets. `None` when no price is known, which the
    /// choice counts as nothing.
    pub single_price: Option<EuroCents>,
    /// The leg's pass options, in the order of `LegPlan::pass_options`.
    pub pass_options: Vec<PassOptionSummary>,
}

/// What a pass option of a leg costs, as the choice of a pass sees it. It mirrors
/// `PassJourneyOption` without the journey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub struct PassOptionSummary {
    /// The journey's cost in minutes of train travel, without the price.
    pub cost_minutes: u32,
    /// What the pass does not cover, in euro cents.
    pub price_cents: EuroCents,
    /// How many travel days the journey uses.
    pub days: PassDays,
    /// The first travel day it uses.
    pub first_date: NaiveDate,
}

#[cfg(test)]
mod tests {
    //! The tests cover the rides of a day leg with single tickets, then add the types of a pass
    //! and of a live price.

    use std::num::NonZeroU32;

    use crate::itinerary::TripPlaceId;
    use crate::money::EuroCents;
    use crate::plan::{Journey, LegPlanningResult};
    use crate::snapshot_testing::day_leg;
    use crate::tickets::{
        BookingLink, BookingLinkKind, ForeignAmount, Price, PriceKind, PriceSource, PriceTotal,
        StrategyKind, TicketItem, TicketLeg, TicketPlan, TicketProduct, TicketRide, TicketStrategy,
    };

    /// Returns a price of a range in cents from a named source.
    fn price(low: u32, high: u32, kind: PriceKind) -> Price {
        Price {
            low: EuroCents(low),
            high: EuroCents(high),
            kind,
            source: PriceSource {
                name: "Operator shop".into(),
                note: "A price for one adult.".into(),
                as_of: None,
                page: None,
            },
            original: None,
        }
    }

    /// Returns the chosen journey of the day leg as the frontend hands it over.
    fn ticket_leg() -> TicketLeg {
        let LegPlanningResult::Found(plan) = day_leg() else {
            panic!("The day leg has a plan.");
        };
        TicketLeg {
            arrival_place_id: TripPlaceId(NonZeroU32::MIN),
            journey: plan.chosen_journey.clone(),
            stations: plan.station_table.to_vec(),
        }
    }

    /// Returns the trains of a leg as the tickets screen shows them.
    fn ticket_rides(leg: &TicketLeg) -> Vec<TicketRide> {
        let journey: &Journey = &leg.journey;
        journey
            .rides()
            .map(|ride| {
                let from = &leg.stations[usize::from(ride.boarding_station.0)];
                let to = &leg.stations[usize::from(ride.alighting_station.0)];
                TicketRide {
                    leg_arrival_place_id: leg.arrival_place_id,
                    train_label: ride.train_label.clone(),
                    from_name: from.name.clone(),
                    to_name: to.name.clone(),
                    departure_time: ride.departure_time,
                    arrival_time: ride.arrival_time,
                    time_zone: from.time_zone.clone(),
                    offers_berths: ride.offers_berths,
                    layout_links: ride.layout_links.clone(),
                }
            })
            .collect()
    }

    /// A ticket plan names the tickets that cover each ride.
    #[test]
    fn a_ticket_plan_covers_each_ride_with_a_ticket() {
        let rides = ticket_rides(&ticket_leg());
        let ticket = TicketItem {
            id: 1,
            product: TicketProduct::SingleTicket,
            title: "Amsterdam to Wien".into(),
            detail: "Both trains of the day.".into(),
            ride_indices: vec![0, 1],
            price: price(9900, 15900, PriceKind::Range),
            booking_link: Some(BookingLink {
                label: "Open the shop".into(),
                url: "https://example.org/shop".into(),
                kind: BookingLinkKind::Search,
            }),
            live_quote_request: None,
        };
        let strategy = TicketStrategy {
            kind: StrategyKind::SingleTickets,
            title: "Single tickets".into(),
            total: PriceTotal {
                low: ticket.price.low,
                high: ticket.price.high,
                kind: ticket.price.kind,
            },
            covers: vec![vec![ticket.id]; rides.len()],
            items: vec![ticket],
            notes: Vec::new(),
        };
        let plan = TicketPlan {
            rides,
            strategies: vec![strategy],
            traveller_name: None,
            notes: vec!["The plan assumes an adult.".into()],
        };

        assert_eq!(plan.rides[0].from_name, "Amsterdam-Centraal");
        assert_eq!(plan.rides[1].to_name, "Wien Hbf");
        assert_eq!(plan.strategies[0].covers.len(), plan.rides.len());
        let json = serde_json::to_string(&plan).unwrap();
        assert_eq!(serde_json::from_str::<TicketPlan>(&json).unwrap(), plan);
    }

    /// The optimizer decides with the middle of the range of a price.
    #[test]
    fn the_middle_of_a_range_decides() {
        assert_eq!(
            price(9900, 15900, PriceKind::Range).middle(),
            EuroCents(12_900)
        );
        let in_francs = Price {
            original: Some(ForeignAmount {
                hundredths: 5000,
                currency: "CHF".into(),
            }),
            ..price(5300, 5300, PriceKind::Live)
        };
        assert_eq!(in_francs.middle(), EuroCents(5300));
    }

    /// The maximum of several kinds of price is the one with the lowest confidence.
    #[test]
    fn the_lowest_confidence_is_the_maximum_kind() {
        let kinds = [PriceKind::Live, PriceKind::Range, PriceKind::Formula];
        assert_eq!(kinds.into_iter().max(), Some(PriceKind::Range));
    }

    /// An Interrail pass as a way to cover the trip.
    mod passes {
        use chrono::NaiveDate;

        use crate::money::EuroCents;
        use crate::pass_days::PassDays;
        use crate::tickets::{
            PassOptionSummary, PassScenario, PassScenarioLeg, ScenarioPass, StrategyKind,
            TicketProduct,
        };

        /// A pass names the days that it is used on, and reservations are separate tickets.
        #[test]
        fn a_pass_names_its_travel_days() {
            let first_valid_date = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();
            let products = [
                TicketProduct::InterrailPass {
                    pass_id: "global-4-in-1-month".into(),
                    first_valid_date,
                    travel_days: vec![first_valid_date],
                },
                TicketProduct::Reservation,
                TicketProduct::NightAccommodation,
            ];
            let json = serde_json::to_value(&products).unwrap();
            assert_eq!(json[0]["InterrailPass"]["travel_days"][0], "2026-10-14");
            assert_eq!(json[1], "Reservation");
            assert_eq!(
                serde_json::to_value(StrategyKind::Pass).unwrap(),
                serde_json::json!("Pass")
            );
        }

        /// A scenario names the pass option that each leg takes.
        #[test]
        fn a_scenario_names_the_pass_option_of_each_leg() {
            let date = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();
            let option = PassOptionSummary {
                cost_minutes: 600,
                price_cents: EuroCents(1300),
                days: PassDays::new(1).unwrap(),
                first_date: date,
            };
            let leg = PassScenarioLeg {
                date,
                single_cost_minutes: 587,
                single_price: Some(EuroCents(12_900)),
                pass_options: vec![option],
            };
            let scenario = PassScenario {
                pass: Some(ScenarioPass {
                    name: "Interrail Global Pass, 4 days in 1 month".into(),
                    first_valid_date: date,
                    last_valid_date: NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
                    price: EuroCents(28_300),
                }),
                pass_option_of_leg: vec![Some(0)],
                minutes: option.cost_minutes,
                price: EuroCents(29_600),
            };
            let taken = scenario.pass_option_of_leg[0].map(usize::from).unwrap();
            assert_eq!(
                scenario.price.0,
                scenario.pass.as_ref().unwrap().price.0 + leg.pass_options[taken].price_cents.0
            );
        }
    }

    /// The requests and answers of a booking site.
    mod live_prices {
        use chrono::NaiveDate;

        use crate::money::EuroCents;
        use crate::tickets::tests::price;
        use crate::tickets::{
            AccommodationRequest, LiveQuote, LiveQuoteRequest, PriceKind, PriceObservation,
            RideDescription, RunDescription, SimilarTrip, SiteSearch,
        };
        use crate::time::UnixTimeMinutes;
        use crate::trip::TravelClass;

        /// Returns the run of one night train from Vienna to Rome.
        fn night_run() -> RunDescription {
            RunDescription {
                from_station: "Wien Hbf".into(),
                to_station: "Roma Termini".into(),
                local_departure: NaiveDate::from_ymd_opt(2026, 10, 16)
                    .unwrap()
                    .and_hms_opt(19, 23, 0)
                    .unwrap(),
                rides: vec![RideDescription {
                    operator: "oebb".into(),
                    category: "NJ".into(),
                    from_country: Some("AT".into()),
                    to_country: Some("IT".into()),
                    distance_metres: 1_150_000,
                    offers_berths: true,
                    train: "NJ 295".into(),
                }],
            }
        }

        /// A request for the accommodation of a night train names the train and the run.
        #[test]
        fn a_request_names_the_search_and_the_run() {
            let request = LiveQuoteRequest {
                booking_link: "https://example.org/shop".into(),
                first_departure_time: UnixTimeMinutes(29_870_000),
                ride_count: 1,
                train_labels: vec!["NJ 295".into()],
                travel_class: TravelClass::Second,
                site_search: Some(SiteSearch {
                    origin_code: "8100003".into(),
                    destination_code: "8308409".into(),
                    local_departure: "2026-10-16T19:23".into(),
                }),
                run: Some(night_run()),
                refresh: false,
                accommodation: Some(AccommodationRequest {
                    train: "NJ 295".into(),
                    with_pass: true,
                    seat_estimate: Some(EuroCents(2900)),
                }),
            };
            let json = serde_json::to_string(&request).unwrap();
            assert_eq!(
                serde_json::from_str::<LiveQuoteRequest>(&json).unwrap(),
                request
            );
        }

        /// A request without the optional fields reads with their default values.
        #[test]
        fn a_request_without_optional_fields_reads_with_defaults() {
            let json = r#"{
                "booking_link": "https://example.org/shop",
                "first_departure_time": 29870000,
                "ride_count": 2,
                "travel_class": "Second"
            }"#;
            let request: LiveQuoteRequest = serde_json::from_str(json).unwrap();
            assert!(request.train_labels.is_empty());
            assert_eq!(request.site_search, None);
            assert_eq!(request.run, None);
            assert!(!request.refresh);
            assert_eq!(request.accommodation, None);
        }

        /// The answer of a site is a price, no sale, or the price of a similar trip.
        #[test]
        fn a_site_answers_with_a_price_or_a_similar_trip() {
            let similar = SimilarTrip {
                price: price(4900, 4900, PriceKind::Live),
                trains: vec!["NJ 233".into()],
                first_departure_time: UnixTimeMinutes(29_870_060),
            };
            let answers = [
                LiveQuote::Priced(price(5900, 5900, PriceKind::Live)),
                LiveQuote::Unavailable,
                LiveQuote::Similar(similar),
            ];
            let json = serde_json::to_string(&answers).unwrap();
            assert_eq!(
                serde_json::from_str::<[LiveQuote; 3]>(&json).unwrap(),
                answers
            );
        }

        /// A price that was saved without the train of each ride still reads.
        #[test]
        fn a_saved_price_reads_without_the_train_of_each_ride() {
            let observation = PriceObservation {
                run: night_run(),
                price: EuroCents(5900),
                original: None,
                looked_up_on: NaiveDate::from_ymd_opt(2026, 9, 1).unwrap(),
                source: "Operator shop".into(),
            };
            let mut json = serde_json::to_value(&observation).unwrap();
            json["run"]["rides"][0]
                .as_object_mut()
                .unwrap()
                .remove("train");
            let read: PriceObservation = serde_json::from_value(json).unwrap();
            assert_eq!(read.run.rides[0].train, "");
            assert_eq!(read.price, observation.price);
        }
    }
}
