//! The rides that the examples count as fixed fares, for scores per pricing class.
//!
//! A fixed fare has the same price on every lookup of the same route. The list names the
//! categories of each operator that sell fixed fares, from the published fare rules of the
//! operator. A ride that the list does not name counts as a dynamic fare.

/// The categories of one operator that sell fixed fares.
enum FixedCategories {
    /// Every category of the operator, except the ones named.
    AllExcept(&'static [&'static str]),
    /// Only the categories named.
    Only(&'static [&'static str]),
}

/// The operators with fixed fares, by their id in `data/operators.toml`.
const FIXED_FARES: &[(&str, FixedCategories)] = &[
    (
        "ns",
        FixedCategories::AllExcept(&["Eurocity Direct", "ICE", "EC", "IC"]),
    ),
    ("arriva", FixedCategories::AllExcept(&[])),
    ("blauwnet-arriva", FixedCategories::AllExcept(&[])),
    ("blauwnet-keolis", FixedCategories::AllExcept(&[])),
    ("rrreis-arriva", FixedCategories::AllExcept(&[])),
    ("rrreis-keolis", FixedCategories::AllExcept(&[])),
    ("r-net-qbuzz", FixedCategories::AllExcept(&[])),
    ("sncb", FixedCategories::AllExcept(&["EC", "ICE"])),
    ("sbb", FixedCategories::Only(&["S", "R", "RE", "PE"])),
    ("bls", FixedCategories::Only(&["S", "R", "RE", "PE"])),
    ("sob", FixedCategories::Only(&["S", "R", "RE", "PE"])),
    ("rhb", FixedCategories::Only(&["S", "R", "RE", "PE"])),
    ("thurbo", FixedCategories::Only(&["S", "R", "RE", "PE"])),
    ("koleje-mazowieckie", FixedCategories::AllExcept(&[])),
    ("koleje-wielkopolskie", FixedCategories::AllExcept(&[])),
    ("polregio", FixedCategories::AllExcept(&[])),
    ("pkp-intercity", FixedCategories::Only(&["TLK", "IC"])),
    ("cd", FixedCategories::Only(&["Os", "Sp", "R"])),
    ("mav", FixedCategories::AllExcept(&["EC", "RJX"])),
    ("gysev", FixedCategories::AllExcept(&["EC", "RJX"])),
    ("zssk", FixedCategories::AllExcept(&[])),
    ("db-regio", FixedCategories::AllExcept(&[])),
    ("laenderbahn", FixedCategories::AllExcept(&[])),
    ("db-fernverkehr", FixedCategories::Only(&["RE"])),
    ("oebb", FixedCategories::Only(&["S", "R", "REX", "CJX"])),
    ("trenitalia", FixedCategories::Only(&["REG", "RV"])),
    ("sncf", FixedCategories::Only(&["TER"])),
    (
        "renfe",
        FixedCategories::Only(&["Cercanías", "MD", "REGIONAL", "REG.EXP."]),
    ),
    ("dsb", FixedCategories::Only(&["DSB S-tog"])),
];

/// Returns the pricing class of a ride, `fixed` or `dynamic`, by its operator and category.
/// Categories compare without regard to case, as in the kind rules of the price model.
pub fn pricing_class(operator: &str, category: &str) -> &'static str {
    let named = |categories: &[&str]| {
        categories
            .iter()
            .any(|named| named.to_lowercase() == category.to_lowercase())
    };
    let fixed = FIXED_FARES
        .iter()
        .find(|(id, _)| *id == operator)
        .is_some_and(|(_, categories)| match categories {
            FixedCategories::AllExcept(excluded) => !named(excluded),
            FixedCategories::Only(included) => named(included),
        });
    if fixed { "fixed" } else { "dynamic" }
}

/// The largest ratio between the high and the low end of a range that the app shows as one
/// amount, the same as `NARROW_RANGE_RATIO` of the interface.
const NARROW_RANGE_RATIO: f64 = 1.06;

/// The width in euros that a range can always have and still show as one amount, the same as
/// `NARROW_RANGE_MINIMUM_CENTS` of the interface.
const NARROW_RANGE_MINIMUM_EURO: f64 = 0.20;

/// The largest width in euros of a range that shows as one amount, the same as
/// `NARROW_RANGE_MAXIMUM_CENTS` of the interface.
const NARROW_RANGE_MAXIMUM_EURO: f64 = 4.00;

/// Returns whether the app shows a range from `low` to `high` euros as one amount, by the same
/// rule as `roundEstimate` of the interface.
pub fn is_narrow(low: f64, high: f64) -> bool {
    let largest_width = (NARROW_RANGE_RATIO - 1.0) * low;
    let largest_width = largest_width.clamp(NARROW_RANGE_MINIMUM_EURO, NARROW_RANGE_MAXIMUM_EURO);
    low > 0.0 && high - low <= largest_width
}
