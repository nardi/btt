//! Integer newtypes whose constructor checks a range.
//!
//! The macro `bounded_integer!` defines such a type. Its constructor and its deserialization
//! return a `ValueOutOfRangeError` for a value outside the range.

use thiserror::Error;

/// Returned when a value falls outside the range its type allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("{type_name} must be between {minimum} and {maximum}, got {value}")]
pub struct ValueOutOfRangeError {
    /// Name of the type that rejected the value.
    pub type_name: &'static str,
    /// The rejected value.
    pub value: i64,
    /// Smallest allowed value.
    pub minimum: i64,
    /// Largest allowed value.
    pub maximum: i64,
}

/// Defines a newtype over an integer with a single named field and a checked range.
///
/// The field stays private, so the only ways to build a value are `new` and `TryFrom`.
/// Deserialization goes through `new` as well. The type serializes and exports to TypeScript
/// as a plain number.
macro_rules! bounded_integer {
    (
        $(#[$type_meta:meta])*
        $type_name:ident { $field:ident: $integer:ty } in $minimum:expr, $maximum:expr
    ) => {
        $(#[$type_meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, specta::Type)]
        #[specta(type = $integer)]
        pub struct $type_name {
            $field: $integer,
        }

        impl $type_name {
            /// Smallest allowed value.
            pub const MINIMUM: $integer = $minimum;
            /// Largest allowed value.
            pub const MAXIMUM: $integer = $maximum;

            /// Checks the range and wraps the value.
            ///
            /// # Errors
            ///
            /// Returns an error when the value is outside `MINIMUM..=MAXIMUM`.
            #[allow(unused_comparisons, clippy::cast_lossless)]
            pub const fn new(
                $field: $integer,
            ) -> Result<Self, $crate::bounded::ValueOutOfRangeError> {
                if $field < Self::MINIMUM || $field > Self::MAXIMUM {
                    return Err($crate::bounded::ValueOutOfRangeError {
                        type_name: stringify!($type_name),
                        value: $field as i64,
                        minimum: Self::MINIMUM as i64,
                        maximum: Self::MAXIMUM as i64,
                    });
                }
                Ok(Self { $field })
            }

            /// Returns the wrapped value.
            pub const fn $field(self) -> $integer {
                self.$field
            }
        }

        impl TryFrom<$integer> for $type_name {
            type Error = $crate::bounded::ValueOutOfRangeError;

            fn try_from(value: $integer) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$type_name> for $integer {
            fn from(value: $type_name) -> Self {
                value.$field
            }
        }

        impl serde::Serialize for $type_name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serde::Serialize::serialize(&self.$field, serializer)
            }
        }

        impl<'de> serde::Deserialize<'de> for $type_name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = <$integer as serde::Deserialize>::deserialize(deserializer)?;
                Self::new(value).map_err(serde::de::Error::custom)
            }
        }
    };
}

pub(crate) use bounded_integer;

#[cfg(test)]
mod tests {
    //! The tests define a count of coaches with the macro and then construct values of it.

    use crate::bounded::ValueOutOfRangeError;

    bounded_integer! {
        /// Number of coaches of a train, from 1 to 20.
        CoachCount { coaches: u8 } in 1, 20
    }

    /// A value in the range reads back from the new type.
    #[test]
    fn a_value_in_the_range_is_stored() {
        let count = CoachCount::new(8).unwrap();
        assert_eq!(count.coaches(), 8);
        assert_eq!(u8::from(count), 8);
        assert_eq!(serde_json::to_string(&count).unwrap(), "8");
    }

    /// A value outside the range gives an error that names the type and the range.
    #[test]
    fn a_value_outside_the_range_is_refused() {
        let error = CoachCount::try_from(21).unwrap_err();
        assert_eq!(
            error,
            ValueOutOfRangeError {
                type_name: "CoachCount",
                value: 21,
                minimum: 1,
                maximum: 20,
            }
        );
        assert_eq!(
            error.to_string(),
            "CoachCount must be between 1 and 20, got 21"
        );
    }

    /// Deserialization checks the range too.
    ///
    /// A stored document cannot then create a value that the constructor refuses.
    #[test]
    fn deserialization_refuses_a_value_outside_the_range() {
        assert!(serde_json::from_str::<CoachCount>("0").is_err());
        assert_eq!(
            serde_json::from_str::<CoachCount>("20").unwrap(),
            CoachCount::new(20).unwrap()
        );
    }
}
