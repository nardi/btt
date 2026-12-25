//! Prices planned journeys for the planner, with the sources the ticket plan uses.

use std::sync::Arc;

use btt_fares::{FareData, PriceBook};
use btt_model::{EuroRange, Journey, LegPlanStation};
use btt_planner::{
    JourneyPricer, RidePassRow, RidePassTable, RidePriceClass, RidePriceRow, RidePriceTable,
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
                    takes: self
                        .data
                        .reservations
                        .pass_accepted(&class.category, &class.operator),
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

    fn price_table(&self, classes: &[RidePriceClass]) -> Option<RidePriceTable> {
        let model = self.data.price_model.read();
        let classes: Vec<btt_fares::RouteClass> = classes
            .iter()
            .map(|class| btt_fares::RouteClass {
                operator: class.operator.clone(),
                category: class.category.clone(),
                offers_berths: class.offers_berths,
                country: btt_fares::country_of_time_zone(&class.time_zone).map(Into::into),
            })
            .collect();
        let table = btt_fares::PriceTable::from_model(&model, &classes);
        let rows = table
            .rows()
            .iter()
            .map(|row| RidePriceRow {
                constant: row.constant,
                distance: row.distance,
                curve: row.curve,
                base: row.base,
                shift: row.shift,
            })
            .collect();
        Some(RidePriceTable {
            rows,
            reference_kilometres: table.reference_kilometres(),
        })
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the prices that the planner gets.
    //!
    //! The planner calls `PriceBookJourneyPricer` through the `JourneyPricer` trait.

    use std::sync::Arc;

    use btt_fares::{FareData, PriceBook};
    use btt_planner::{JourneyPricer, RidePriceClass};

    use crate::planning_testing::{create_trip_to_krakow, load_fare_data, plan_first_leg};
    use crate::pricing::PriceBookJourneyPricer;

    /// Creates the pricer of the apps on the given fare data.
    fn create_pricer(data: Arc<FareData>) -> PriceBookJourneyPricer {
        let book = Arc::new(PriceBook::from_data(&data));
        PriceBookJourneyPricer::new(data, book)
    }

    /// Returns the classes of an Austrian and an Italian train.
    fn ride_classes() -> [RidePriceClass; 2] {
        let austrian = RidePriceClass {
            operator: "oebb".into(),
            category: "RJX".into(),
            offers_berths: false,
            time_zone: "Europe/Vienna".into(),
        };
        let italian = RidePriceClass {
            operator: "italo".into(),
            category: "ITALO".into(),
            offers_berths: false,
            time_zone: "Europe/Rome".into(),
        };
        [austrian, italian]
    }

    /// A planned journey has a price for single tickets and a price for a pass holder.
    #[test]
    fn a_planned_journey_has_a_price() {
        let pricer = create_pricer(load_fare_data());
        let (_, plan) = plan_first_leg(&create_trip_to_krakow());

        let single = pricer.journey_price(&plan.chosen_journey, &plan.station_table);
        let on_pass = pricer.journey_price_with_pass(&plan.chosen_journey, &plan.station_table);

        assert!(on_pass.unwrap().low() < single.unwrap().low());
    }

    /// The search gets one row of prices for each class of ride.
    #[test]
    fn each_class_of_ride_has_a_row_of_prices() {
        let pricer = create_pricer(load_fare_data());

        let table = pricer.price_table(&ride_classes()).unwrap();

        assert_eq!(table.rows.len(), 2);
        assert!(table.reference_kilometres > 0.0);
    }

    /// The search learns which classes of ride a pass takes.
    #[test]
    fn a_pass_does_not_take_each_class() {
        let pricer = create_pricer(load_fare_data());

        let table = pricer.pass_price_table(&ride_classes()).unwrap();

        assert!(table.rows[0].takes);
        assert!(!table.rows[1].takes);
    }

    /// Without a pass in the catalogue, the planner gets no table of pass prices.
    ///
    /// It then searches no leg on the travel days of a pass.
    #[test]
    fn an_empty_pass_catalogue_gives_no_pass_table() {
        let mut data = (*load_fare_data()).clone();
        data.passes.passes.clear();
        let pricer = create_pricer(Arc::new(data));

        assert!(pricer.pass_price_table(&ride_classes()).is_none());
    }
}
