//! A table of prices per class of ride, built from the posterior of the price model, so a
//! search can price millions of rides without running the model.

use smol_str::SmolStr;

use crate::PriceModel;
use crate::price_model::base_term;
use crate::price_model::distance_knots::{KNOT_COUNT, knot_values};
use crate::tariff::LengthTariff;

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

/// The price of the rides of one class as a function of the distance, from the posterior mean of
/// the price model.
///
/// The row contains the prior of the class and its corrections, as in the model. It leaves out the
/// border surcharge, because the search prices a ride by the station it boards at. It also leaves
/// out the last prices of routes and the regional offsets, because a class has many routes and can
/// be in several regions.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceRow {
    /// The sum of the terms that do not depend on the distance.
    pub(crate) constant: f64,
    /// The learned offset at each knot of the distance.
    pub(crate) knots: [f64; KNOT_COUNT],
    /// The part of the log price that the constant and the knots correct.
    pub(crate) prior: RowPrior,
}

/// The part of a price row that depends on the prior of its class.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RowPrior {
    /// The class has a length tariff.
    LengthTariff(LengthTariff),
    /// The class has price levels. The log price is
    /// `constant + distance × u + curve × u² + base × b`, where `u` is
    /// `log((km + shift) / (reference + shift))` and `b` is the base fare term of the model.
    PriceLevels {
        /// The coefficient of the log distance, the sum of every slope of the class.
        distance: f64,
        /// The coefficient of the squared log distance.
        curve: f64,
        /// The coefficient of the base fare term.
        base: f64,
        /// The kilometres that the country adds to the distance.
        shift_kilometres: f64,
        /// The distance at which the constant holds, in kilometres.
        reference_kilometres: f64,
    },
}

impl PriceRow {
    /// Returns the price in euro of a ride of a distance in kilometres.
    pub fn price_euro(&self, kilometres: f64) -> f64 {
        let correction = self.constant
            + knot_values(kilometres)
                .into_iter()
                .map(|(knot, value)| self.knots[knot] * value)
                .sum::<f64>();
        match &self.prior {
            RowPrior::LengthTariff(tariff) => tariff.price_euro(kilometres) * correction.exp(),
            RowPrior::PriceLevels {
                distance,
                curve,
                base,
                shift_kilometres,
                reference_kilometres,
            } => {
                let log_distance = ((kilometres.max(0.0) + shift_kilometres)
                    / (reference_kilometres + shift_kilometres))
                    .ln();
                (correction
                    + distance * log_distance
                    + curve * log_distance * log_distance
                    + base * base_term(kilometres))
                .exp()
            }
        }
    }
}

/// The price rows of route classes, built once from the posterior mean of the price model.
/// A row is a snapshot: prices the model learns later do not change it.
#[derive(Debug, Clone)]
pub struct PriceTable {
    /// The rows, in the order the classes were given.
    rows: Vec<PriceRow>,
}

impl PriceTable {
    /// Builds the table from the posterior mean of the model, one row per class.
    pub fn from_model(model: &PriceModel, classes: &[RouteClass]) -> Self {
        Self {
            rows: classes.iter().map(|class| model.price_row(class)).collect(),
        }
    }

    /// Returns the rows, in the order the classes were given.
    pub fn rows(&self) -> &[PriceRow] {
        &self.rows
    }
}
