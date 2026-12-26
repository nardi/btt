//! The priors and tables of the price model, read from `price_model.toml` and
//! `operators.toml`.

use std::collections::HashMap;

use serde::Deserialize;
use smol_str::SmolStr;

use crate::FareDataError;

/// A coarse class of train that operators share, which the model pools across countries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrainKind {
    /// Trains on high-speed lines, such as ICE, TGV and Frecciarossa.
    HighSpeed,
    /// Other long-distance trains, such as IC, EC and Railjet.
    LongDistance,
    /// Regional and suburban trains.
    Regional,
    /// Trains with couchettes or sleepers.
    Night,
    /// Buses, such as rail replacement buses.
    Bus,
}

impl TrainKind {
    /// Returns how strongly the kind sets the price of a run that mixes kinds. A run takes the
    /// kind with the highest rank among its trains.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Bus => 0,
            Self::Regional => 1,
            Self::LongDistance => 2,
            Self::HighSpeed => 3,
            Self::Night => 4,
        }
    }

    /// Returns the name of the kind for the note of a price.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::HighSpeed => "high-speed",
            Self::LongDistance => "long-distance",
            Self::Regional => "regional",
            Self::Night => "night",
            Self::Bus => "bus",
        }
    }
}

/// Whether the fare of a train is the same on every lookup or moves with demand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PricingClass {
    /// A fare from a tariff, which is the same on every lookup of the same route, such as a
    /// Dutch or a Polish regional fare.
    Fixed,
    /// A fare that changes with the day and the demand, such as a saver fare.
    #[default]
    Dynamic,
}

impl PricingClass {
    /// Returns the name of the class as `price_model.toml` writes it.
    pub fn text(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Dynamic => "dynamic",
        }
    }
}

/// The level that every country starts from.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct GlobalLevel {
    /// Price per kilometre at a slope of 1, in euro.
    pub euro_per_kilometre: f64,
    /// Prior mean of the slope on the log distance.
    pub slope: f64,
    /// Prior standard deviation of the global intercept.
    pub intercept_standard_deviation: f64,
    /// Prior standard deviation of the global slope.
    pub slope_standard_deviation: f64,
}

/// Prior standard deviations of the offsets on the log price.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Spread {
    /// Of a country's intercept.
    pub country: f64,
    /// Of a country's slope.
    pub country_slope: f64,
    /// Of an operator's offset.
    pub operator: f64,
    /// Of an operator's slope.
    pub operator_slope: f64,
    /// Of the base fare term of an operator.
    pub operator_base: f64,
    /// Of the bend of an operator's tariff.
    pub operator_curve: f64,
    /// Of a kind's intercept.
    pub kind: f64,
    /// Of a kind's slope.
    pub kind_slope: f64,
    /// Of the offset of a kind in one country.
    pub country_kind: f64,
    /// Of the offset of a category of one operator.
    pub category: f64,
    /// Of the surcharge of a run that crosses a border.
    pub border: f64,
    /// Of the global base fare term. A spread of 0 leaves the term out.
    #[serde(default)]
    pub base: f64,
    /// Of the base fare term of a country. A spread of 0 leaves the term out.
    #[serde(default)]
    pub country_base: f64,
    /// Of the bend of a country's distance curve. A spread of 0 leaves the term out.
    #[serde(default)]
    pub country_curve: f64,
    /// Of the offset of a category in one country, shared by its operators. A spread of 0
    /// leaves the term out.
    #[serde(default)]
    pub country_category: f64,
    /// Of the offset of a kind of train in one region of a country in `region_countries`. A
    /// spread of 0 leaves the term out.
    #[serde(default)]
    pub region_kind: f64,
    /// Of the border surcharge as a base fare that fades with the distance. A spread of 0
    /// leaves the term out.
    #[serde(default)]
    pub border_base: f64,
    /// Of the border surcharge of one operator. A spread of 0 leaves the term out.
    #[serde(default)]
    pub border_operator: f64,
    /// Of each knot of the distance curve of an operator with fixed fares. A spread of 0 leaves
    /// the terms out.
    #[serde(default)]
    pub operator_knot: f64,
    /// Of the change of the fixed fares of an operator from one year to the next. A spread of 0
    /// leaves the terms out.
    #[serde(default)]
    pub operator_year: f64,
}

/// How live prices correct a published length tariff.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct TariffCorrections {
    /// Prior standard deviation of the correction of an operator at every distance.
    pub level: f64,
    /// Prior standard deviation of the correction of an operator at each knot of the distance.
    pub knot: f64,
    /// Prior standard deviation of the change from one year to the next, for the years after the
    /// year of the tariff.
    pub year: f64,
    /// Standard deviation of the log price of a ticket at the tariff around the corrected tariff.
    pub noise: f64,
    /// The share of the live prices that are at the tariff, before the model sees the price. The
    /// other live prices are from another fare, such as the tariff of a region.
    pub tariff_share: f64,
    /// Standard deviation of the log price of another fare around the tariff.
    pub other_fare: f64,
}

impl Default for TariffCorrections {
    fn default() -> Self {
        Self {
            level: 0.005,
            knot: 0.002,
            year: 0.04,
            noise: 0.02,
            tariff_share: 0.7,
            other_fare: 0.5,
        }
    }
}

/// How much a live price for one run says about another run that rides some of the same trains.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SharedTrains {
    /// The share of the variance of a fare around the model that two runs on the same trains
    /// have in common, when they are the same run. The rest is noise of each run alone. A share
    /// of 0 leaves the live prices of other runs out.
    pub common_share: f64,
    /// The most live runs the model keeps to compare with.
    pub kept_runs: usize,
}

impl Default for SharedTrains {
    fn default() -> Self {
        Self {
            common_share: 0.9,
            kept_runs: 64,
        }
    }
}

/// How the last live price of a route with a fixed fare sets the estimate of a run.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct RoutePrices {
    /// The standard deviation of the log price around the last live price of the route.
    pub standard_deviation: f64,
}

impl Default for RoutePrices {
    fn default() -> Self {
        Self {
            standard_deviation: 0.02,
        }
    }
}

/// A rule that gives the pricing class of trains by their operator and category.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct PricingRule {
    /// The pricing class of the trains the rule matches.
    pub pricing: PricingClass,
    /// The operators the rule is for.
    pub operators: Vec<SmolStr>,
    /// The categories the rule matches, compared without regard to case. Empty means every
    /// category.
    #[serde(default)]
    pub categories: Vec<SmolStr>,
}

/// The prior of the noise of a single fare around the model.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct NoisePrior {
    /// Standard deviation of the log price.
    pub standard_deviation: f64,
    /// Number of observations the prior counts as.
    pub prior_weight: f64,
    /// Number of observations that the noise of a kind of train in every country counts as in
    /// the noise of that kind in one country. A weight of 0 leaves the level out, and the
    /// country's noise then shrinks towards the prior.
    #[serde(default)]
    pub kind_weight: f64,
    /// Number of observations that the noise of a kind of train in a country counts as in the
    /// noise of an operator. A weight of 0 leaves the level out.
    #[serde(default)]
    pub operator_weight: f64,
}

/// Prior means of the kind offsets.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct KindOffsets {
    /// Of high-speed trains.
    pub high_speed: f64,
    /// Of long-distance trains.
    pub long_distance: f64,
    /// Of regional trains.
    pub regional: f64,
    /// Of night trains.
    pub night: f64,
    /// Of buses.
    pub bus: f64,
}

impl KindOffsets {
    /// Returns the prior mean of the offset of a kind.
    pub(crate) fn of(&self, kind: TrainKind) -> f64 {
        match kind {
            TrainKind::HighSpeed => self.high_speed,
            TrainKind::LongDistance => self.long_distance,
            TrainKind::Regional => self.regional,
            TrainKind::Night => self.night,
            TrainKind::Bus => self.bus,
        }
    }
}

/// The price level of one country.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct CountryLevel {
    /// Two-letter code of the country.
    pub code: SmolStr,
    /// Price per kilometre at the reference distance, in euro.
    pub euro_per_kilometre: f64,
    /// The shift of the distance, which stands in for a base fee.
    pub shift_kilometres: Option<f64>,
    /// Prior mean of the slope on the distance. A country without one has the global slope.
    pub slope: Option<f64>,
    /// Prior standard deviation of the country's terms, when it is surer than the default.
    pub standard_deviation: Option<f64>,
    /// Largest prior standard deviation of the slope and the bend over the distance. It keeps
    /// the range of a trip of thousands of kilometres from growing without bounds.
    pub shape_standard_deviation: Option<f64>,
}

/// An operator that prices differently from the rest of its country.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OperatorPrior {
    /// The id of the operator in `operators.toml`.
    pub id: SmolStr,
    /// Prior mean of its offset on the log price.
    #[serde(default)]
    pub offset: f64,
    /// Largest prior standard deviation of the slope and the bend over the distance. It keeps
    /// the range of a trip of thousands of kilometres from growing without bounds.
    pub shape_standard_deviation: Option<f64>,
    /// The kind of its trains when no category rule matches.
    pub kind: Option<TrainKind>,
}

/// A rule that gives the kind of trains by their category.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct KindRule {
    /// The kind of the trains the rule matches.
    pub kind: TrainKind,
    /// The categories the rule matches, compared without regard to case.
    pub categories: Vec<SmolStr>,
    /// The operators the rule is for. Empty means every operator.
    #[serde(default)]
    pub operators: Vec<SmolStr>,
}

/// The contents of `price_model.toml`.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ModelConfig {
    /// Days after which an observation counts half.
    pub half_life_days: f64,
    /// Share of fares that the price range should hold.
    pub interval_share: f64,
    /// Residuals beyond this many standard deviations count less.
    pub outlier_limit: f64,
    /// The shift for a country without one of its own.
    pub default_shift_kilometres: f64,
    /// The distance at which the intercepts hold.
    pub reference_kilometres: f64,
    /// The year of the price levels in the file. Fixed fares can change in every later year.
    pub price_year: i32,
    /// The prior of the noise.
    pub noise: NoisePrior,
    /// How live prices correct a published length tariff.
    #[serde(default)]
    pub length_tariff: TariffCorrections,
    /// How live prices of runs that share trains inform each other.
    #[serde(default)]
    pub shared_trains: SharedTrains,
    /// The level that every country starts from.
    pub global: GlobalLevel,
    /// Prior standard deviations of the offsets.
    pub spread: Spread,
    /// Prior means of the kind offsets.
    pub kind_offsets: KindOffsets,
    /// Price levels of countries.
    #[serde(rename = "country")]
    pub countries: Vec<CountryLevel>,
    /// Operators with a prior of their own.
    #[serde(rename = "operator")]
    pub operators: Vec<OperatorPrior>,
    /// Rules for the kind of a train.
    #[serde(rename = "kind_rule")]
    pub kind_rules: Vec<KindRule>,
    /// How the last live price of a route with a fixed fare sets an estimate.
    #[serde(default)]
    pub route: RoutePrices,
    /// Rules for the pricing class of a train, in order. The first rule that matches counts.
    #[serde(default, rename = "pricing_rule")]
    pub pricing_rules: Vec<PricingRule>,
    /// The countries whose regions get a price level of their own.
    #[serde(default)]
    pub region_countries: Vec<SmolStr>,
}

impl ModelConfig {
    /// Reads the configuration from the text of `price_model.toml`.
    pub(crate) fn from_toml(text: &str) -> Result<Self, FareDataError> {
        let mut config: Self = toml::from_str(text).map_err(|source| FareDataError::Invalid {
            file: "price_model.toml",
            source,
        })?;
        // Categories are compared in lower case, so the rules keep them that way.
        for rule in &mut config.kind_rules {
            for category in &mut rule.categories {
                *category = category.to_lowercase().into();
            }
        }
        for rule in &mut config.pricing_rules {
            for category in &mut rule.categories {
                *category = category.to_lowercase().into();
            }
        }
        let shares_valid = config.interval_share > 0.0
            && config.interval_share < 1.0
            && (0.0..1.0).contains(&config.shared_trains.common_share)
            && config.length_tariff.tariff_share > 0.0
            && config.length_tariff.tariff_share < 1.0;
        let positive = [
            config.half_life_days,
            config.outlier_limit,
            config.reference_kilometres,
            config.noise.standard_deviation,
            config.global.euro_per_kilometre,
            config.global.intercept_standard_deviation,
            config.global.slope_standard_deviation,
            config.route.standard_deviation,
            config.length_tariff.noise,
            config.length_tariff.other_fare,
        ]
        .into_iter()
        .chain(
            config
                .countries
                .iter()
                .map(|country| country.euro_per_kilometre),
        )
        .all(|value| value > 0.0);
        if !shares_valid || !positive {
            return Err(FareDataError::InvalidValue {
                file: "price_model.toml",
                message: "The interval share and the tariff share must be between 0 and 1. The \
                          common share of shared trains must be at least 0 and less than 1. Half \
                          lives, prices, distances and standard deviations must be positive."
                    .to_owned(),
            });
        }
        Ok(config)
    }

    /// Returns the level of a country, if the file lists it.
    pub(crate) fn country(&self, code: &str) -> Option<&CountryLevel> {
        self.countries.iter().find(|country| country.code == code)
    }

    /// Returns the prior of an operator, if the file lists it.
    pub(crate) fn operator(&self, id: &str) -> Option<&OperatorPrior> {
        self.operators.iter().find(|operator| operator.id == id)
    }

    /// Returns the shift of the distance in a country.
    pub(crate) fn shift_kilometres(&self, country: Option<&str>) -> f64 {
        country
            .and_then(|code| self.country(code))
            .and_then(|country| country.shift_kilometres)
            .unwrap_or(self.default_shift_kilometres)
    }

    /// Returns the kind of a train from its operator, its category and whether it has berths.
    pub(crate) fn kind_of(&self, operator: &str, category: &str, offers_berths: bool) -> TrainKind {
        if offers_berths {
            return TrainKind::Night;
        }
        let category = category.to_lowercase();
        self.kind_rules
            .iter()
            .find(|rule| {
                (rule.operators.is_empty() || rule.operators.iter().any(|id| id == operator))
                    && rule.categories.iter().any(|listed| *listed == category)
            })
            .map(|rule| rule.kind)
            .or_else(|| self.operator(operator).and_then(|prior| prior.kind))
            .unwrap_or(TrainKind::Regional)
    }
}

impl ModelConfig {
    /// Returns the pricing class of a train from its operator and its category.
    pub(crate) fn pricing_of(&self, operator: &str, category: &str) -> PricingClass {
        let category = category.to_lowercase();
        self.pricing_rules
            .iter()
            .find(|rule| {
                rule.operators.iter().any(|id| id == operator)
                    && (rule.categories.is_empty()
                        || rule.categories.iter().any(|listed| *listed == category))
            })
            .map_or(PricingClass::Dynamic, |rule| rule.pricing)
    }
}

/// One operator of `operators.toml`, with only the fields the model reads.
#[derive(Deserialize)]
struct OperatorEntry {
    /// The name the app uses for the operator.
    id: SmolStr,
    /// The country of the operator's home network.
    country: SmolStr,
}

/// The operators of `operators.toml`.
#[derive(Deserialize)]
struct OperatorsFile {
    /// The rules in order. One operator can have several.
    operator: Vec<OperatorEntry>,
}

/// Reads the home country of each operator from the text of `operators.toml`.
pub(crate) fn operator_countries(text: &str) -> Result<HashMap<SmolStr, SmolStr>, FareDataError> {
    let file: OperatorsFile = toml::from_str(text).map_err(|source| FareDataError::Invalid {
        file: "operators.toml",
        source,
    })?;
    Ok(file
        .operator
        .into_iter()
        .map(|entry| (entry.id, entry.country))
        .collect())
}
