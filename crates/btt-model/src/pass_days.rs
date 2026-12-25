//! The number of travel days that a journey uses on an Interrail pass.
//!
//! The planned journeys and the tickets both contain this number. The module is separate from
//! both and from the trip, so that the type adds no import between them.

use std::num::NonZeroU8;

use crate::bounded::ValueOutOfRangeError;

/// The number of travel days a journey uses on a pass, from 1 to 3. A journey over midnight
/// uses the day it leaves on and the morning after, and a long one takes a third day.
///
/// The field stays private, so the only ways to build a value are `new` and `TryFrom`.
/// Deserialization goes through `new` as well, so a bad file cannot bypass the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, specta::Type)]
#[specta(type = u8)]
pub struct PassDays {
    days: NonZeroU8,
}

impl PassDays {
    /// Smallest allowed number of days.
    pub const MINIMUM: u8 = 1;
    /// Largest allowed number of days.
    pub const MAXIMUM: u8 = 3;

    /// Checks the range and wraps the value.
    ///
    /// # Errors
    ///
    /// Returns an error when the value is outside `MINIMUM..=MAXIMUM`.
    #[allow(unused_comparisons, clippy::cast_lossless)]
    pub const fn new(days: u8) -> Result<Self, ValueOutOfRangeError> {
        if days < Self::MINIMUM || days > Self::MAXIMUM {
            return Err(ValueOutOfRangeError {
                type_name: "PassDays",
                value: days as i64,
                minimum: Self::MINIMUM as i64,
                maximum: Self::MAXIMUM as i64,
            });
        }
        // The range check above keeps `days` away from zero.
        Ok(Self {
            days: match NonZeroU8::new(days) {
                Some(days) => days,
                None => std::unreachable!(),
            },
        })
    }

    /// Returns the number of travel days.
    #[must_use]
    pub const fn days(self) -> u8 {
        self.days.get()
    }
}

impl TryFrom<u8> for PassDays {
    type Error = ValueOutOfRangeError;

    fn try_from(days: u8) -> Result<Self, Self::Error> {
        Self::new(days)
    }
}

impl From<PassDays> for u8 {
    fn from(days: PassDays) -> Self {
        days.days.get()
    }
}

impl serde::Serialize for PassDays {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&self.days.get(), serializer)
    }
}

impl<'de> serde::Deserialize<'de> for PassDays {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let days = u8::deserialize(deserializer)?;
        Self::new(days).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the range of `PassDays` and its form in a document.

    use crate::bounded::ValueOutOfRangeError;
    use crate::pass_days::PassDays;

    /// A journey over midnight uses two travel days, which a document stores as a plain number.
    #[test]
    fn a_number_of_days_is_a_number_in_a_document() {
        let days = PassDays::new(2).unwrap();
        assert_eq!(days.days(), 2);
        assert_eq!(u8::from(days), 2);
        assert_eq!(serde_json::to_string(&days).unwrap(), "2");
        assert_eq!(serde_json::from_str::<PassDays>("2").unwrap(), days);
    }

    /// A number outside the range from 1 to 3 is an error, in code and in a document.
    #[test]
    fn a_number_outside_the_range_is_rejected() {
        assert_eq!(
            PassDays::try_from(PassDays::MAXIMUM + 1),
            Err(ValueOutOfRangeError {
                type_name: "PassDays",
                value: 4,
                minimum: 1,
                maximum: 3,
            })
        );
        assert!(PassDays::new(PassDays::MINIMUM - 1).is_err());
        assert!(serde_json::from_str::<PassDays>("0").is_err());
        assert!(serde_json::from_str::<PassDays>("4").is_err());
    }
}
