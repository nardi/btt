//! Amounts of money in euro cents, and price estimates with a low end, a median and a high end.
//!
//! The planned journeys and the tickets both contain prices. The module is separate from both, so
//! that neither has to import the other one for the type of an amount.

use serde::{Deserialize, Serialize};
use specta::Type;
use thiserror::Error;

/// An amount of money in euro cents.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type,
)]
#[serde(transparent)]
pub struct EuroCents(pub u32);

impl EuroCents {
    /// No money.
    pub const ZERO: Self = Self(0);

    /// Rounds an amount in euro to whole cents. A negative amount becomes zero.
    pub fn from_euro(euro: f64) -> Self {
        // The clamp keeps the rounded value within `u32`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Self((euro * 100.0).round().clamp(0.0, f64::from(u32::MAX)) as u32)
    }

    /// Returns the amount in euro.
    pub fn euro(self) -> f64 {
        f64::from(self.0) / 100.0
    }

    /// Adds two amounts, saturating at the largest amount.
    #[must_use]
    pub fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

/// An estimated price with its low end, its median and its high end. The median is the number
/// the planner decides with, and the ends go along for display.
///
/// The fields stay private, so the only way to build a value is the constructor, which checks
/// that low is no more than median and median no more than high. Deserialization goes through
/// the constructor too, so a bad file cannot bypass the check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Type)]
pub struct EuroRange {
    /// The low end of the estimate.
    low: EuroCents,
    /// The median of the estimate.
    median: EuroCents,
    /// The high end of the estimate.
    high: EuroCents,
}

impl<'de> Deserialize<'de> for EuroRange {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The three ends as they travel, in the order the constructor checks them.
        #[derive(Deserialize)]
        struct EuroRangeEnds {
            low: EuroCents,
            median: EuroCents,
            high: EuroCents,
        }
        let ends = EuroRangeEnds::deserialize(deserializer)?;
        Self::new(ends.low, ends.median, ends.high).map_err(serde::de::Error::custom)
    }
}

/// Returned when the ends of a `EuroRange` are not in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the range must hold low <= median <= high, got {low}, {median}, {high} euro cents")]
pub struct UnorderedEuroRangeError {
    /// The low end that was rejected, in euro cents.
    pub low: u32,
    /// The median that was rejected, in euro cents.
    pub median: u32,
    /// The high end that was rejected, in euro cents.
    pub high: u32,
}

impl EuroRange {
    /// Checks the order of the ends and wraps them.
    ///
    /// # Errors
    ///
    /// Returns an error when `low` is more than `median` or `median` is more than `high`.
    pub fn new(
        low: EuroCents,
        median: EuroCents,
        high: EuroCents,
    ) -> Result<Self, UnorderedEuroRangeError> {
        if low > median || median > high {
            return Err(UnorderedEuroRangeError {
                low: low.0,
                median: median.0,
                high: high.0,
            });
        }
        Ok(Self { low, median, high })
    }

    /// Returns the low end of the estimate.
    pub fn low(self) -> EuroCents {
        self.low
    }

    /// Returns the median of the estimate.
    pub fn median(self) -> EuroCents {
        self.median
    }

    /// Returns the high end of the estimate.
    pub fn high(self) -> EuroCents {
        self.high
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the conversion and the sum of amounts, and for the order of the ends
    //! of a price estimate.

    use crate::money::{EuroCents, EuroRange, UnorderedEuroRangeError};

    /// An amount in euro becomes the nearest number of cents, and converts back to euro.
    #[test]
    fn an_amount_in_euro_becomes_cents() {
        let price = EuroCents::from_euro(12.349);
        assert_eq!(price, EuroCents(1235));
        assert!((price.euro() - 12.35).abs() < 1e-9);
        assert_eq!(
            price.saturating_add(EuroCents::from_euro(3.0)),
            EuroCents(1535)
        );
    }

    /// An estimate returns the three ends that it was created with.
    #[test]
    fn an_estimate_has_three_ends() {
        let estimate = EuroRange::new(EuroCents(4900), EuroCents(6900), EuroCents(9900)).unwrap();
        assert_eq!(estimate.low(), EuroCents(4900));
        assert_eq!(estimate.median(), EuroCents(6900));
        assert_eq!(estimate.high(), EuroCents(9900));
        let document = serde_json::to_string(&estimate).unwrap();
        assert_eq!(document, r#"{"low":4900,"median":6900,"high":9900}"#);
        assert_eq!(
            serde_json::from_str::<EuroRange>(&document).unwrap(),
            estimate
        );
    }

    /// Special cases and failures.
    mod limits {
        use super::{EuroCents, EuroRange, UnorderedEuroRangeError};

        /// An amount below zero becomes zero, and a sum stops at the largest amount.
        #[test]
        fn amounts_stay_in_range() {
            assert_eq!(EuroCents::from_euro(-5.0), EuroCents::ZERO);
            assert_eq!(
                EuroCents(u32::MAX).saturating_add(EuroCents(1)),
                EuroCents(u32::MAX)
            );
        }

        /// An estimate whose ends are not in order is an error with the three rejected amounts.
        #[test]
        fn unordered_ends_are_rejected() {
            assert_eq!(
                EuroRange::new(EuroCents(6900), EuroCents(4900), EuroCents(9900)),
                Err(UnorderedEuroRangeError {
                    low: 6900,
                    median: 4900,
                    high: 9900,
                })
            );
            assert!(EuroRange::new(EuroCents(4900), EuroCents(9900), EuroCents(6900)).is_err());
        }

        /// Deserialization checks the order of the ends as well.
        #[test]
        fn unordered_ends_in_a_document_are_rejected() {
            let document = r#"{"low":6900,"median":4900,"high":9900}"#;
            assert!(serde_json::from_str::<EuroRange>(document).is_err());
        }
    }
}
