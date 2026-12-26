//! Prices planned journeys for the planner, with the sources the ticket plan uses.

use std::sync::Arc;

use btt_fares::{FareData, PriceBook};
use btt_model::{EuroRange, Journey, LegPlanStation};
use btt_planner::{
    JourneyPricer, RidePassRow, RidePassTable, RidePriceClass, RidePriceCurve,
    RidePriceCurveRequest,
};

/// Prices a journey through the ticket optimizer, so the price the plan shows and the price
/// the Tickets screen shows come from the same sources.
pub struct PriceBookJourneyPricer {
    /// The tariffs, reservation rules and price model.
    data: Arc<FareData>,
    /// The sources that price single tickets.
    book: Arc<PriceBook>,
}

impl PriceBookJourneyPricer {
    /// Shares the fare data and the price book the app plans and prices tickets with.
    pub fn new(data: Arc<FareData>, book: Arc<PriceBook>) -> Self {
        Self { data, book }
    }
}

impl JourneyPricer for PriceBookJourneyPricer {
    fn journey_price(&self, journey: &Journey, stations: &[LegPlanStation]) -> Option<EuroRange> {
        btt_ticketing::journey_price(journey, stations, &self.data, &self.book)
    }

    fn journey_price_with_pass(
        &self,
        journey: &Journey,
        stations: &[LegPlanStation],
    ) -> Option<EuroRange> {
        btt_ticketing::journey_price_on_pass(journey, stations, &self.data, &self.book)
    }

    fn pass_price_table(&self, classes: &[RidePriceClass]) -> Option<RidePassTable> {
        // Without a pass in the catalogue no leg lies in a pass window, so the planner
        // searches none of them on pass days.
        if self.data.passes.passes.is_empty() {
            return None;
        }
        let rows = classes
            .iter()
            .map(|class| {
                let country = btt_fares::country_of_time_zone(&class.time_zone);
                RidePassRow {
                    takes: self.data.reservations.pass_accepted(
                        &class.category,
                        &class.operator,
                        country,
                    ),
                    cents: btt_ticketing::pass_cents_for_class(
                        &class.category,
                        &class.operator,
                        country,
                        class.offers_berths,
                        &self.data,
                    ),
                }
            })
            .collect();
        Some(RidePassTable { rows })
    }

    fn price_curves(&self, requests: &[RidePriceCurveRequest]) -> Option<Vec<RidePriceCurve>> {
        let model = self.data.price_model.read();
        let classes: Vec<btt_fares::RouteClass> = requests
            .iter()
            .map(|request| btt_fares::RouteClass {
                operator: request.class.operator.clone(),
                category: request.class.category.clone(),
                offers_berths: request.class.offers_berths,
                country: btt_fares::country_of_time_zone(&request.class.time_zone).map(Into::into),
            })
            .collect();
        let table = btt_fares::PriceTable::from_model(&model, &classes);
        Some(
            requests
                .iter()
                .zip(table.rows())
                .map(|(request, row)| {
                    let operator = &request.class.operator;
                    RidePriceCurve::new(request.longest_kilometres, |kilometres| {
                        self.data
                            .commuter_fares
                            .typical_price_euro(operator, kilometres)
                            .unwrap_or_else(|| row.price_euro(kilometres))
                    })
                })
                .collect(),
        )
    }
}
