//! `PriceRow`, the coefficients that give the log price of one class of rides.
//!
//! The price model computes rows and the price table stores them, so the type is in a module that
//! imports neither of them.

/// The log price of the rides of one class, as a search computes it. The price of a ride of
/// `kilometres` is `exp(constant + distance·u + curve·u² + base·b)`, where `u` is the log of
/// the kilometres over the reference distance and `b` fades with the distance the way the
/// model's base term does. The border surcharge is left out, because the search prices a ride
/// by the station it boards at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PriceRow {
    /// The log price at the reference distance, with every offset of the class.
    pub constant: f32,
    /// The coefficient of the log distance, the sum of every slope of the class.
    pub distance: f32,
    /// The coefficient of the squared log distance.
    pub curve: f32,
    /// The coefficient of the base term, which stands in for a base fare.
    pub base: f32,
    /// The kilometres the country's tariff shifts the distance by.
    pub shift: f32,
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `PriceRow`, computed by the price model.

    use crate::price_model::PriceModel;
    use crate::price_row::PriceRow;
    use crate::price_source::RideFacts;

    /// At the reference distance, the constant and the base term of a row give the estimate.
    ///
    /// The log distance is zero there, so the other coefficients do not count.
    #[test]
    fn a_row_gives_the_price_at_the_reference_distance() {
        let model = PriceModel::bundled().unwrap();
        let row: PriceRow = model.route_row("db-fernverkehr", "ICE", false, Some("DE"));
        let kilometres = f64::from(model.reference_kilometres());
        let log_price = f64::from(row.constant) + f64::from(row.base) * 10.0 / (kilometres + 5.0);
        let ride = RideFacts {
            from_country: Some("DE"),
            to_country: Some("DE"),
            operator: "db-fernverkehr",
            category: "ICE",
            distance_kilometres: kilometres,
            offers_berths: false,
            train: "",
            date: None,
        };
        let estimate = model.estimate(&[ride]).unwrap().median;
        assert!((log_price.exp() / estimate - 1.0).abs() < 0.001);
    }
}
