//! A table of prices per class of ride, built from the posterior of the price model, so a
//! search can price millions of rides without running the model.

use std::collections::HashMap;

use rustc_hash::FxBuildHasher;
use smol_str::SmolStr;

use crate::PriceModel;
use crate::price_row::PriceRow;

/// The price rows of route classes, built once from the posterior mean of the price model.
/// A row is a snapshot: prices the model learns later do not change it.
#[derive(Debug, Clone)]
pub struct PriceTable {
    /// The rows, in the order the classes were given.
    rows: Vec<PriceRow>,
    /// Where each class has its row, in the order the classes were given.
    row_by_class: HashMap<RouteClass, usize, FxBuildHasher>,
    /// The distance the log price divides by, in kilometres.
    reference_kilometres: f32,
}

impl PriceTable {
    /// Builds the table from the posterior mean of the model, one row per class.
    pub fn from_model(model: &PriceModel, classes: &[RouteClass]) -> Self {
        let mut row_by_class = HashMap::with_capacity_and_hasher(classes.len(), FxBuildHasher);
        let mut rows = Vec::with_capacity(classes.len());
        for (index, class) in classes.iter().enumerate() {
            row_by_class.insert(class.clone(), index);
            rows.push(model.route_row(
                &class.operator,
                &class.category,
                class.offers_berths,
                class.country.as_deref(),
            ));
        }
        Self {
            rows,
            row_by_class,
            reference_kilometres: model.reference_kilometres(),
        }
    }

    /// Returns the row of a class, or `None` for a class the table was not built with.
    pub fn row(&self, class: &RouteClass) -> Option<&PriceRow> {
        self.row_by_class.get(class).map(|&index| &self.rows[index])
    }

    /// Returns the rows, in the order the classes were given.
    pub fn rows(&self) -> &[PriceRow] {
        &self.rows
    }

    /// Returns the distance the log price divides by, in kilometres.
    pub fn reference_kilometres(&self) -> f32 {
        self.reference_kilometres
    }
}

/// A class of rides that share one price row: their operator, their category, whether their
/// trains have berths, and the country of the station they board at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RouteClass {
    /// The operator as the app names it, such as `db-fernverkehr`. Empty when not known.
    pub operator: SmolStr,
    /// The category of the train, such as "ICE".
    pub category: SmolStr,
    /// Whether the trains have couchettes or sleepers, which makes them a night kind.
    pub offers_berths: bool,
    /// The two-letter code of the country of the boarding station, if known.
    pub country: Option<SmolStr>,
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `PriceTable`, which contains the price rows of route classes for a
    //! search.

    use crate::price_model::PriceModel;
    use crate::price_source::RideFacts;
    use crate::price_table::{PriceTable, RouteClass};

    /// Returns the route class of an operator, category and country.
    fn class(
        operator: &str,
        category: &str,
        offers_berths: bool,
        country: Option<&str>,
    ) -> RouteClass {
        RouteClass {
            operator: operator.into(),
            category: category.into(),
            offers_berths,
            country: country.map(Into::into),
        }
    }

    /// A table has one row for each route class that it was built with.
    #[test]
    fn a_table_has_the_rows_of_its_classes() {
        let model = PriceModel::bundled().unwrap();
        let german = class("db-fernverkehr", "ICE", false, Some("DE"));
        let austrian = class("oebb", "RJX", false, Some("AT"));
        let table = PriceTable::from_model(&model, &[german.clone(), austrian.clone()]);
        assert_eq!(table.rows().len(), 2);
        assert_eq!(table.row(&german), Some(&table.rows()[0]));
        assert_eq!(table.row(&austrian), Some(&table.rows()[1]));
        assert_eq!(table.row(&class("ns", "IC", false, Some("NL"))), None);
    }

    /// The rows give the same prices for single rides as the model estimates.
    ///
    /// A search relies on this to price rides without the model.
    #[test]
    fn the_table_prices_single_rides_as_the_model_estimates_them() {
        let model = PriceModel::bundled().unwrap();
        // The classes the bundle prices, with countries the model knows and one it does not.
        let classes = [
            ("db-fernverkehr", "ICE", false, Some("DE")),
            ("oebb", "RJX", false, Some("AT")),
            ("oebb", "NJ", true, Some("AT")),
            ("ns", "IC", false, Some("NL")),
            ("cfl", "RE", false, Some("LU")),
            ("renfe", "ALVIA", false, Some("ES")),
            ("snalltaget", "NJ", true, Some("SE")),
            ("db-fernverkehr", "ICE", false, None),
        ];
        let table = PriceTable::from_model(
            &model,
            &classes
                .iter()
                .map(|&(operator, category, offers_berths, country)| {
                    class(operator, category, offers_berths, country)
                })
                .collect::<Vec<_>>(),
        );
        // A small deterministic generator of distances, from 5 km to 1500 km.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut distance = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            #[expect(clippy::cast_precision_loss)]
            let share = (state >> 33) as f64 / f64::from(u32::MAX);
            5.0 + share * 1495.0
        };
        for &(operator, category, offers_berths, country) in &classes {
            let row = *table
                .row(&class(operator, category, offers_berths, country))
                .unwrap();
            for _ in 0..125 {
                let kilometres = distance();
                let facts = [RideFacts {
                    from_country: country,
                    to_country: country,
                    operator,
                    category,
                    distance_kilometres: kilometres,
                    offers_berths,
                    train: "",
                    date: None,
                }];
                let estimate = model.estimate(&facts).unwrap().median;
                let shift = f64::from(row.shift);
                let u =
                    ((kilometres + shift) / (f64::from(table.reference_kilometres()) + shift)).ln();
                let base = 10.0 / (kilometres + 5.0);
                let tabled = (f64::from(row.constant)
                    + f64::from(row.distance) * u
                    + f64::from(row.curve) * u * u
                    + f64::from(row.base) * base)
                    .exp();
                let share = (tabled - estimate) / estimate;
                assert!(
                    share.abs() < 0.001,
                    "{operator} {category} at {kilometres:.0} km: table {tabled:.4}, estimate {estimate:.4}"
                );
            }
        }
    }
}
