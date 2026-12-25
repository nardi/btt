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
    /// Of the border surcharge as a base fare that fades with the distance. A spread of 0
    /// leaves the term out.
    #[serde(default)]
    pub border_base: f64,
    /// Of the border surcharge of one operator. A spread of 0 leaves the term out.
    #[serde(default)]
    pub border_operator: f64,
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
    /// Price per kilometre at a slope of 1, in euro.
    pub euro_per_kilometre: f64,
    /// The shift of the distance, which stands in for a base fee.
    pub shift_kilometres: Option<f64>,
    /// Prior standard deviation of the country's terms, when it is surer than the default.
    pub standard_deviation: Option<f64>,
}

/// An operator that prices differently from the rest of its country.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct OperatorPrior {
    /// The id of the operator in `operators.toml`.
    pub id: SmolStr,
    /// Prior mean of its offset on the log price.
    #[serde(default)]
    pub offset: f64,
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
    /// The prior of the noise.
    pub noise: NoisePrior,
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
        let shares_valid = config.interval_share > 0.0
            && config.interval_share < 1.0
            && (0.0..1.0).contains(&config.shared_trains.common_share);
        let positive = [
            config.half_life_days,
            config.outlier_limit,
            config.reference_kilometres,
            config.noise.standard_deviation,
            config.global.euro_per_kilometre,
            config.global.intercept_standard_deviation,
            config.global.slope_standard_deviation,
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
                message: "the interval share must lie between 0 and 1, the common share of \
                          shared trains from 0 up to 1, and half lives, prices, distances and \
                          standard deviations must be positive"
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

#[cfg(test)]
mod tests {
    //! Demonstrations for `ModelConfig`, the priors and tables of the price model.
    //!
    //! `CONFIG` is a small `price_model.toml` with one country, one operator and one rule for a
    //! kind of train.

    use crate::price_model::config::{
        CountryLevel, GlobalLevel, KindOffsets, KindRule, ModelConfig, NoisePrior, OperatorPrior,
        SharedTrains, Spread, TrainKind, operator_countries,
    };

    /// A configuration without the optional weights and spreads.
    const CONFIG: &str = r#"
        half_life_days = 180.0
        interval_share = 0.8
        outlier_limit = 2.0
        default_shift_kilometres = 20.0
        reference_kilometres = 200.0

        [noise]
        standard_deviation = 0.4
        prior_weight = 5.0

        [global]
        euro_per_kilometre = 0.15
        slope = 0.8
        intercept_standard_deviation = 0.5
        slope_standard_deviation = 0.2

        [spread]
        country = 0.3
        country_slope = 0.1
        operator = 0.3
        operator_slope = 0.1
        operator_base = 0.2
        operator_curve = 0.1
        kind = 0.2
        kind_slope = 0.1
        country_kind = 0.1
        category = 0.1
        border = 0.2

        [kind_offsets]
        high_speed = 0.2
        long_distance = 0.0
        regional = -0.2
        night = 0.1
        bus = -0.4

        [[country]]
        code = "CZ"
        euro_per_kilometre = 0.08
        shift_kilometres = 5.0

        [[operator]]
        id = "flixtrain"
        offset = -0.3
        kind = "long_distance"

        [[kind_rule]]
        kind = "high_speed"
        categories = ["ICE"]
    "#;

    /// Returns the configuration that `CONFIG` describes.
    fn config() -> ModelConfig {
        ModelConfig::from_toml(CONFIG).unwrap()
    }

    /// A configuration has a level for all countries and a level for each listed country.
    #[test]
    fn a_listed_country_has_its_own_level() {
        let config = config();
        let GlobalLevel {
            euro_per_kilometre, ..
        } = config.global;
        let czech: &CountryLevel = config.country("CZ").unwrap();
        assert!(czech.euro_per_kilometre < euro_per_kilometre);
        assert!(config.country("DE").is_none());
    }

    /// A country without a shift of its own has the default shift.
    #[test]
    fn the_shift_of_a_country_has_a_default() {
        let config = config();
        assert!((config.shift_kilometres(Some("CZ")) - 5.0).abs() < f64::EPSILON);
        assert!((config.shift_kilometres(Some("DE")) - 20.0).abs() < f64::EPSILON);
        assert!((config.shift_kilometres(None) - 20.0).abs() < f64::EPSILON);
    }

    /// The category of a train gives its kind, and then the operator does.
    ///
    /// Categories are compared without regard to case. A train with berths is a night train, and
    /// a train that no rule matches is regional.
    #[test]
    fn the_kind_of_a_train_has_an_order_of_sources() {
        let config = config();
        let rule: &KindRule = &config.kind_rules[0];
        assert_eq!(rule.categories, ["ice"]);
        assert!(rule.operators.is_empty());
        assert_eq!(config.kind_of("db", "Ice", false), TrainKind::HighSpeed);
        let flixtrain: &OperatorPrior = config.operator("flixtrain").unwrap();
        assert_eq!(flixtrain.kind, Some(TrainKind::LongDistance));
        assert_eq!(
            config.kind_of("flixtrain", "FLX", false),
            TrainKind::LongDistance
        );
        assert_eq!(config.kind_of("db", "RE", false), TrainKind::Regional);
        assert_eq!(config.kind_of("db", "ICE", true), TrainKind::Night);
    }

    /// Each kind of train has a prior offset, a name and a rank.
    ///
    /// A run with several kinds of train has the kind with the highest rank.
    #[test]
    fn kinds_of_train_have_offsets_and_ranks() {
        let offsets: KindOffsets = config().kind_offsets;
        assert!(offsets.of(TrainKind::HighSpeed) > offsets.of(TrainKind::Bus));
        assert!(TrainKind::Night.rank() > TrainKind::HighSpeed.rank());
        assert!(TrainKind::Regional.rank() > TrainKind::Bus.rank());
        assert_eq!(TrainKind::LongDistance.text(), "long-distance");
    }

    /// A file can omit the optional weights and spreads.
    ///
    /// A weight or a spread of 0 leaves its level or its term out of the model.
    #[test]
    fn omitted_terms_are_zero() {
        let config = config();
        let NoisePrior {
            kind_weight,
            operator_weight,
            ..
        } = config.noise;
        let Spread {
            base,
            country_base,
            border_operator,
            ..
        } = config.spread;
        for value in [
            kind_weight,
            operator_weight,
            base,
            country_base,
            border_operator,
        ] {
            assert!(value.abs() < f64::EPSILON);
        }
        let shared: SharedTrains = config.shared_trains;
        assert_eq!(shared.kept_runs, SharedTrains::default().kept_runs);
    }

    /// The operators file gives the home country of each operator.
    #[test]
    fn an_operator_has_a_home_country() {
        let text = "[[operator]]\nid = \"oebb\"\ncountry = \"AT\"";
        let countries = operator_countries(text).unwrap();
        assert_eq!(countries["oebb"], "AT");
    }

    /// A share or a price outside its range is not accepted.
    #[test]
    fn impossible_values_are_rejected() {
        let share = CONFIG.replace("interval_share = 0.8", "interval_share = 1.5");
        assert!(ModelConfig::from_toml(&share).is_err());
        let price = CONFIG.replace("euro_per_kilometre = 0.08", "euro_per_kilometre = 0.0");
        assert!(ModelConfig::from_toml(&price).is_err());
    }
}
