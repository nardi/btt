//! The knots of the learned distance curve of an operator. The curve is a sum of piecewise linear
//! basis functions on the log distance, so a price at one distance changes the curve only between
//! the neighbours of the two nearest knots. A regression on powers of the distance does not have
//! that property. The terms with a published tariff and the terms without one use the same knots.

/// The number of knots.
pub(crate) const KNOT_COUNT: usize = 13;

/// The distance of the first knot, in kilometres.
const FIRST_KNOT_KILOMETRES: f64 = 5.0;

/// The distance of the last knot, in kilometres.
const LAST_KNOT_KILOMETRES: f64 = 700.0;

/// Returns the index and the value of the two basis functions that are not zero at a distance in
/// kilometres. The values add up to 1. A distance before the first knot or beyond the last knot
/// gets the values at that knot.
pub(crate) fn knot_values(kilometres: f64) -> [(usize, f64); 2] {
    let ratio =
        kilometres.clamp(FIRST_KNOT_KILOMETRES, LAST_KNOT_KILOMETRES) / FIRST_KNOT_KILOMETRES;
    // The knots have equal steps on the log distance.
    #[expect(clippy::cast_precision_loss)]
    let position =
        (KNOT_COUNT - 1) as f64 * ratio.ln() / (LAST_KNOT_KILOMETRES / FIRST_KNOT_KILOMETRES).ln();
    // The position is between 0 and `KNOT_COUNT - 1`.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let knot = (position as usize).min(KNOT_COUNT - 2);
    #[expect(clippy::cast_precision_loss)]
    let share = position - knot as f64;
    [(knot, 1.0 - share), (knot + 1, share)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_move_from_one_knot_to_the_next() {
        for kilometres in [0.0, 5.0, 20.0, 137.0, 700.0, 2000.0] {
            let [(low, low_value), (high, high_value)] = knot_values(kilometres);
            assert_eq!(high, low + 1);
            assert!(high < KNOT_COUNT);
            assert!(
                (low_value + high_value - 1.0).abs() < 1e-9,
                "{kilometres} km"
            );
            assert!(
                (-1e-9..=1.0 + 1e-9).contains(&high_value),
                "{kilometres} km"
            );
        }
        assert_eq!(knot_values(5.0)[0], (0, 1.0));
        let [_, (last, value)] = knot_values(2000.0);
        assert_eq!(last, KNOT_COUNT - 1);
        assert!((value - 1.0).abs() < 1e-9);
    }
}
