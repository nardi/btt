//! The price model, which estimates the lowest single fare for one adult in second class from
//! the operator, the kind of train and the distance of a run, and learns from every live price
//! the app sees.
//!
//! The model is a Bayesian linear regression on the log price with one-hot features. The log
//! price is a level per country, an offset per operator and a shape that all countries share.
//! `docs/price-model.md` describes the model and the reasons for its form.

mod config;
mod posterior;

use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use btt_model::{EuroCents, FareKind, Price, PriceKind, PriceObservation, PriceSource};
use chrono::NaiveDate;
use smol_str::SmolStr;

use crate::FareDataError;
use crate::price_book::{RideFacts, TicketPriceSource};
use crate::tariff::BandTariff;
use config::ModelConfig;
pub use config::{PricingClass, TrainKind};
use posterior::Posterior;

/// Live prices below this many euro are left out, because their logarithm says nothing about
/// a fare, such as the zero of free travel.
const LOWEST_OBSERVED_EURO: f64 = 0.5;

/// A term of the regression.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Feature {
    /// The global intercept, the log price at the reference distance.
    Intercept,
    /// The global slope on the log distance.
    Slope,
    /// The offset of a country's intercept.
    Country(SmolStr),
    /// The offset of a country's slope.
    CountrySlope(SmolStr),
    /// The offset of an operator.
    Operator(SmolStr),
    /// The offset of an operator's slope, for an operator with a tariff of its own.
    OperatorSlope(SmolStr),
    /// The base fare of an operator's tariff, as a term that fades with the distance.
    OperatorBase(SmolStr),
    /// The bend of an operator's tariff over the distance, such as a taper on long trips.
    OperatorCurve(SmolStr),
    /// The offset of a kind of train, shared by all countries.
    Kind(TrainKind),
    /// The offset of the slope of a kind of train, shared by all countries.
    KindSlope(TrainKind),
    /// The offset of a kind of train in one country.
    CountryKind(SmolStr, TrainKind),
    /// The offset of a category of one operator, with the category in upper case.
    Category(SmolStr, SmolStr),
    /// The surcharge of a run that crosses a border.
    Border,
    /// The base fare that all tariffs share, as a term that fades with the distance.
    Base,
    /// The base fare of a country's tariffs.
    CountryBase(SmolStr),
    /// The bend of a country's distance curve.
    CountryCurve(SmolStr),
    /// The offset of a category in one country, shared by the operators that run it.
    CountryCategory(SmolStr, SmolStr),
    /// The border surcharge as a base fare that fades with the distance.
    BorderBase,
    /// The border surcharge of one operator.
    BorderOperator(SmolStr),
    /// The offset of the prices of a band tariff from its published prices, by its id.
    BandTariff(SmolStr),
    /// The offset of a kind of train in a region, by the NUTS code of the region.
    RegionKind(SmolStr, TrainKind),
}

/// What the mean of the log price of a run starts from.
#[derive(Debug, Clone, PartialEq)]
enum PriceBase {
    /// The terms of the model alone.
    Curve,
    /// The log of the price of a band tariff, to which the offset of the tariff is added.
    BandTariff {
        /// The id of the tariff.
        id: SmolStr,
        /// The log of the band price in euro for the length of the run.
        log_price: f64,
    },
}

impl PriceBase {
    /// Returns the part of the log price that does not come from the terms.
    fn log_offset(&self) -> f64 {
        match self {
            Self::Curve => 0.0,
            Self::BandTariff { log_price, .. } => *log_price,
        }
    }
}

/// What the model reads from a run of trains.
struct RunSummary<'a> {
    /// The operator of the longest ride. Empty when not known.
    operator: &'a str,
    /// The category of the longest ride, in upper case.
    category: SmolStr,
    /// The country of a run inside one country. For a run across a border, the home country of
    /// its operator, or else the country its longest ride leaves from.
    country: Option<SmolStr>,
    /// The kind with the highest rank among the rides.
    kind: TrainKind,
    /// The total length of the rides.
    kilometres: f64,
    /// Whether the rides touch more than one country.
    crosses_border: bool,
    /// The pricing class of the longest ride.
    pricing: PricingClass,
    /// The route of the run, when the rides name its end stations.
    route: Option<RouteKey>,
    /// What the mean of the log price starts from.
    base: PriceBase,
    /// The NUTS code of the region of the boarding station of the longest ride, for a run
    /// inside a country of `region_countries`. Empty otherwise.
    region: SmolStr,
}

/// A route by its operator and its two end stations, in either direction.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RouteKey {
    /// The operator of the longest ride.
    operator: SmolStr,
    /// The end station whose name sorts first.
    first_station: SmolStr,
    /// The other end station.
    second_station: SmolStr,
}

impl RouteKey {
    /// Returns the key of a route between two stations, or `None` when a name is not known.
    fn new(operator: &str, from_station: &str, to_station: &str) -> Option<Self> {
        if from_station.is_empty() || to_station.is_empty() {
            return None;
        }
        let (first, second) = if from_station <= to_station {
            (from_station, to_station)
        } else {
            (to_station, from_station)
        };
        Some(Self {
            operator: operator.into(),
            first_station: first.into(),
            second_station: second.into(),
        })
    }
}

/// The live prices the model has seen for one route.
#[derive(Debug, Clone)]
struct RouteRecord {
    /// The rides of the latest lookup, to compare its prices with the model.
    rides: Vec<StoredRide>,
    /// The number of lookups, each scaled by the share that forgetting has left of it.
    weight: f64,
    /// The sum of the log prices of the lookups, scaled in the same way.
    log_price_sum: f64,
    /// The number of lookups, for the note of a price.
    lookups: u32,
}

/// A group of fixed fares that shares an estimate of the mixture noise.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum MixtureGroup {
    /// The fixed fares of every operator.
    All,
    /// The fixed fares of one operator.
    Operator(SmolStr),
}

/// The running estimate of the mixture noise of one group of fixed fares.
#[derive(Debug, Clone, Copy, Default)]
struct MixtureEstimate {
    /// The sum of the shares of the observations that the narrow part explains.
    narrow_weight: f64,
    /// The sum of the squared residuals, each scaled by the share of the narrow part.
    narrow_squared_residuals: f64,
    /// The sum of the shares of the observations that the wide part explains.
    wide_weight: f64,
    /// The sum of the squared residuals, each scaled by the share of the wide part.
    wide_squared_residuals: f64,
}

impl MixtureEstimate {
    /// Returns the mixture, a mean of a prior mixture that counts as `prior_weight`
    /// observations and the residuals.
    fn mixture(self, prior: Mixture, prior_weight: f64) -> Mixture {
        let narrow_prior = prior_weight * prior.narrow_share;
        let wide_prior = prior_weight - narrow_prior;
        Mixture {
            narrow_share: (narrow_prior + self.narrow_weight)
                / (prior_weight + self.narrow_weight + self.wide_weight),
            narrow_variance: (narrow_prior * prior.narrow_variance + self.narrow_squared_residuals)
                / (narrow_prior + self.narrow_weight),
            wide_variance: (wide_prior * prior.wide_variance + self.wide_squared_residuals)
                / (wide_prior + self.wide_weight),
        }
    }
}

/// A mixture of two normal distributions of the log price around its mean.
#[derive(Debug, Clone, Copy)]
struct Mixture {
    /// The share of the narrow part.
    narrow_share: f64,
    /// The variance of the narrow part.
    narrow_variance: f64,
    /// The variance of the wide part.
    wide_variance: f64,
}

impl Mixture {
    /// Returns the variance of the whole mixture.
    fn variance(self) -> f64 {
        self.narrow_share * self.narrow_variance + (1.0 - self.narrow_share) * self.wide_variance
    }

    /// Returns the share of the narrow part in the density of a residual.
    fn narrow_responsibility(self, residual: f64) -> f64 {
        let density =
            |variance: f64| (-0.5 * residual * residual / variance).exp() / variance.sqrt();
        let narrow = self.narrow_share * density(self.narrow_variance);
        let wide = (1.0 - self.narrow_share) * density(self.wide_variance);
        if narrow + wide > 0.0 {
            narrow / (narrow + wide)
        } else {
            0.0
        }
    }

    /// Returns the mixture with the variance of each part mapped by a function.
    fn map_variances(self, map: impl Fn(f64) -> f64) -> Self {
        Self {
            narrow_share: self.narrow_share,
            narrow_variance: map(self.narrow_variance),
            wide_variance: map(self.wide_variance),
        }
    }

    /// Returns the distance from the median to each end of the range that holds `share` of the
    /// mixture. The parts have the same median, so the range is symmetric, and a bisection on
    /// the distribution function finds its end.
    fn half_width(self, share: f64) -> f64 {
        let held = |distance: f64| {
            let part = |variance: f64| 2.0 * standard_normal_cdf(distance / variance.sqrt()) - 1.0;
            self.narrow_share * part(self.narrow_variance)
                + (1.0 - self.narrow_share) * part(self.wide_variance)
        };
        let mut low = 0.0;
        let mut high = 10.0 * self.narrow_variance.max(self.wide_variance).sqrt();
        for _ in 0..60 {
            let middle = f64::midpoint(low, high);
            if held(middle) < share {
                low = middle;
            } else {
                high = middle;
            }
        }
        f64::midpoint(low, high)
    }
}

/// The noise of a single fare around the model.
#[derive(Debug, Clone, Copy)]
enum FareNoise {
    /// A normal distribution with this variance, for a dynamic fare.
    Normal(f64),
    /// A mixture of two normal distributions, for a fixed fare.
    Mixture(Mixture),
}

impl FareNoise {
    /// Returns the variance of the noise.
    fn variance(self) -> f64 {
        match self {
            Self::Normal(variance) => variance,
            Self::Mixture(mixture) => mixture.variance(),
        }
    }

    /// Returns the noise with each variance mapped by a function.
    fn map_variances(self, map: impl Fn(f64) -> f64) -> Self {
        match self {
            Self::Normal(variance) => Self::Normal(map(variance)),
            Self::Mixture(mixture) => Self::Mixture(mixture.map_variances(map)),
        }
    }
}

/// A group of runs that shares an estimate of the noise.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum NoiseGroup {
    /// The runs of one kind of train in every country.
    Kind(TrainKind),
    /// The runs of one kind of train in one country, empty when not known.
    CountryKind(SmolStr, TrainKind),
    /// The runs of one operator.
    Operator(SmolStr),
}

/// The running estimate of the noise of one group of runs.
#[derive(Debug, Clone, Copy, Default)]
struct NoiseEstimate {
    /// The sum of the squared residuals that the noise explains.
    squared_residuals: f64,
    /// The number of observations behind the sum.
    weight: f64,
}

impl NoiseEstimate {
    /// Returns the variance of the log price, a mean of a prior variance that counts as
    /// `prior_weight` observations and the residuals.
    fn variance(self, prior_variance: f64, prior_weight: f64) -> f64 {
        (prior_weight * prior_variance + self.squared_residuals) / (prior_weight + self.weight)
    }
}

/// An estimate of the lowest fare of a run, in euro.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceEstimate {
    /// The median of the fare.
    pub median: f64,
    /// The low end of the range that holds the interval share of fares.
    pub low: f64,
    /// The high end of that range.
    pub high: f64,
    /// The kind of train the run counts as.
    pub kind: TrainKind,
    /// The country whose level the run takes, if known.
    pub country: Option<SmolStr>,
    /// The number of live prices the model has learned from for the operator of the run.
    pub operator_observations: u32,
    /// The number of live prices the model has learned from for the country of the run.
    pub country_observations: u32,
    /// The trains of the run that a live price for the same day also covers, such as `ICE 848`.
    /// The estimate leans on that price. Empty when no such price is known.
    pub shared_trains: Vec<SmolStr>,
    /// The pricing class of the longest ride of the run.
    pub pricing: PricingClass,
    /// The number of earlier live prices of the same route that the estimate leans on.
    pub route_lookups: u32,
}

/// One ride of a run that a live price covered, kept to compare with other runs.
#[derive(Debug, Clone)]
struct StoredRide {
    /// The operator as the app names it. Empty when not known.
    operator: SmolStr,
    /// Category of the train.
    category: SmolStr,
    /// Country of the boarding station, if known.
    from_country: Option<SmolStr>,
    /// Country of the alighting station, if known.
    to_country: Option<SmolStr>,
    /// Length of the ride along its line, in kilometres.
    kilometres: f64,
    /// Whether the train has berths.
    offers_berths: bool,
    /// The train as category and number. Empty when not known.
    train: SmolStr,
    /// The NUTS code of the region of the boarding station. Empty when not known.
    from_region: SmolStr,
}

impl StoredRide {
    /// Returns the ride as the facts that the model estimates from.
    fn facts(&self) -> RideFacts<'_> {
        RideFacts {
            from_country: self.from_country.as_deref(),
            to_country: self.to_country.as_deref(),
            operator: &self.operator,
            category: &self.category,
            distance_kilometres: self.kilometres,
            offers_berths: self.offers_berths,
            train: &self.train,
            date: None,
            from_station: "",
            to_station: "",
            from_region: &self.from_region,
        }
    }
}

/// A run that a live price covered, kept so that runs on the same trains can lean on its price.
#[derive(Debug, Clone)]
struct LiveRun {
    /// The day of the first departure.
    date: NaiveDate,
    /// The rides of the run.
    rides: Vec<StoredRide>,
    /// The log of the price in euro.
    log_price: f64,
}

/// What a live price of another run changes in the estimate of a run that shares trains with it.
struct SharedAdjustment {
    /// The amount to add to the log price.
    shift: f64,
    /// The amount to take off the noise variance, because part of the noise is known.
    noise_reduction: f64,
    /// The trains that both runs ride.
    trains: Vec<SmolStr>,
}

/// An estimate of the log price of a run before the live prices of other runs are taken in.
struct LogEstimate<'a> {
    /// What the model reads from the run.
    summary: RunSummary<'a>,
    /// The mean of the log price.
    mean: f64,
    /// The variance of the mean, from the weights.
    parameter_variance: f64,
    /// The variance of a single fare around the mean.
    noise_variance: f64,
    /// The shape of the noise of a single fare around the mean.
    noise: FareNoise,
}

/// What the earlier live prices of the same route change in the estimate of a run.
struct RouteAdjustment {
    /// The amount to add to the log price.
    shift: f64,
    /// The share of the variance of the mean and of the noise between routes that the earlier
    /// prices leave.
    remaining_share: f64,
    /// The variance between two lookups of the route, which no earlier price takes away.
    lookup_variance: f64,
    /// The number of earlier live prices of the route.
    lookups: u32,
}

/// The price model with its posterior.
#[derive(Debug, Clone)]
pub struct PriceModel {
    /// The priors and tables.
    config: ModelConfig,
    /// The home country of each operator.
    operator_countries: HashMap<SmolStr, SmolStr>,
    /// The index of each term that an observation has involved. Other terms are at their prior.
    feature_indices: HashMap<Feature, usize>,
    /// The posterior of the weights of the terms in `feature_indices`.
    posterior: Posterior,
    /// The number of observations that involved each term, by index.
    observation_counts: Vec<u32>,
    /// The noise of each kind of train in each country. Countries differ a lot here, from the
    /// fixed fares of the Netherlands to the saver and zone fares of Switzerland.
    noise: HashMap<NoiseGroup, NoiseEstimate>,
    /// The day the posterior holds for, which is the day of the latest observation or later.
    current_day: Option<NaiveDate>,
    /// The number of standard deviations from the median to each end of the price range.
    interval_half_width: f64,
    /// The latest runs with named trains that a live price covered, oldest first.
    live_runs: Vec<LiveRun>,
    /// The live prices of each route that the model has seen.
    routes: HashMap<RouteKey, RouteRecord>,
    /// The mixture noise of each group of fixed fares.
    mixtures: HashMap<MixtureGroup, MixtureEstimate>,
    /// The noise between two lookups of the same route with a fixed fare, by operator.
    lookup_noise: HashMap<SmolStr, NoiseEstimate>,
    /// The published band tariffs. The first one that covers a run of the fixed class prices it.
    band_tariffs: Vec<BandTariff>,
}

impl PriceModel {
    /// Builds the model at its prior from the texts of `price_model.toml`, `operators.toml` and
    /// `tariffs.toml`.
    pub(crate) fn from_files(
        config_text: &str,
        operators_text: &str,
        tariffs_text: &str,
    ) -> Result<Self, FareDataError> {
        let config = ModelConfig::from_toml(config_text)?;
        let interval_half_width = standard_normal_quantile(0.5 + config.interval_share / 2.0);
        Ok(Self {
            operator_countries: config::operator_countries(operators_text)?,
            config,
            feature_indices: HashMap::new(),
            posterior: Posterior::new(),
            observation_counts: Vec::new(),
            noise: HashMap::new(),
            current_day: None,
            interval_half_width,
            live_runs: Vec::new(),
            routes: HashMap::new(),
            mixtures: HashMap::new(),
            lookup_noise: HashMap::new(),
            band_tariffs: crate::tariff::band_tariffs_from_toml(tariffs_text)?,
        })
    }

    /// Builds the model at its prior from the compiled-in files, without the seed observations.
    ///
    /// # Errors
    ///
    /// Returns an error when a file does not parse or holds an impossible value.
    pub fn prior() -> Result<Self, FareDataError> {
        Self::from_files(
            crate::PRICE_MODEL_TOML,
            crate::OPERATORS_TOML,
            crate::TARIFFS_TOML,
        )
    }

    /// Builds the model at its prior from the text of a `price_model.toml` and the compiled-in
    /// operators, without the seed observations. The examples compare configurations with it.
    ///
    /// # Errors
    ///
    /// Returns an error when the text does not parse or holds an impossible value.
    pub fn with_config(config_text: &str) -> Result<Self, FareDataError> {
        Self::from_files(config_text, crate::OPERATORS_TOML, crate::TARIFFS_TOML)
    }

    /// Builds the model from the compiled-in files and learns from the seed observations.
    ///
    /// # Errors
    ///
    /// Returns an error when a file does not parse or holds an impossible value.
    pub fn bundled() -> Result<Self, FareDataError> {
        let mut model = Self::from_files(
            crate::PRICE_MODEL_TOML,
            crate::OPERATORS_TOML,
            crate::TARIFFS_TOML,
        )?;
        for observation in seed_observations(crate::PRICE_SEED_JSONL)? {
            model.observe(&observation);
        }
        Ok(model)
    }

    /// Returns the number of live prices the model has learned from.
    pub fn observation_count(&self) -> u32 {
        self.feature_indices
            .get(&Feature::Intercept)
            .map_or(0, |&index| self.observation_counts[index])
    }

    /// Reads what the model needs from a run of rides, or `None` for an empty run.
    fn run_summary<'a>(&self, rides: &[RideFacts<'a>]) -> Option<RunSummary<'a>> {
        let longest = rides
            .iter()
            .max_by(|a, b| a.distance_kilometres.total_cmp(&b.distance_kilometres))?;
        let kind = rides
            .iter()
            .map(|ride| {
                self.config
                    .kind_of(ride.operator, ride.category, ride.offers_berths)
            })
            .max_by_key(|kind| kind.rank())?;
        let mut countries = rides
            .iter()
            .flat_map(|ride| [ride.from_country, ride.to_country])
            .flatten();
        let first_country = countries.next();
        let crosses_border = countries.any(|country| Some(country) != first_country);
        // A run inside one country costs what that country's trains cost, whoever runs them,
        // such as a German ICE between Basel and Olten. A run across a border takes the level
        // of its operator's home country.
        let country = if crosses_border {
            self.operator_countries
                .get(longest.operator)
                .cloned()
                .or_else(|| longest.from_country.map(SmolStr::from))
        } else {
            first_country.map(SmolStr::from)
        };
        let route = RouteKey::new(
            longest.operator,
            rides.first()?.from_station,
            rides.last()?.to_station,
        );
        let kilometres = rides.iter().map(|ride| ride.distance_kilometres).sum();
        let pricing = self.config.pricing_of(longest.operator, longest.category);
        let base = match pricing {
            PricingClass::Fixed => self
                .band_tariffs
                .iter()
                .find(|tariff| tariff.covers(rides))
                .map_or(PriceBase::Curve, |tariff| PriceBase::BandTariff {
                    id: tariff.id.clone(),
                    log_price: tariff.price_euro(kilometres).ln(),
                }),
            PricingClass::Dynamic => PriceBase::Curve,
        };
        let region = match &country {
            Some(code)
                if !crosses_border
                    && self
                        .config
                        .region_countries
                        .iter()
                        .any(|listed| listed == code) =>
            {
                SmolStr::from(longest.from_region)
            }
            _ => SmolStr::default(),
        };
        Some(RunSummary {
            operator: longest.operator,
            category: longest.category.to_uppercase().into(),
            country,
            kind,
            kilometres,
            crosses_border,
            pricing,
            route,
            base,
            region,
        })
    }

    /// Returns the prior mean and standard deviation of a term.
    fn prior_of(&self, feature: &Feature) -> (f64, f64) {
        let config = &self.config;
        let spread = &config.spread;
        // The log price at the reference distance, for a price per kilometre and a shift.
        let level = |euro_per_kilometre: f64, shift: f64| {
            (euro_per_kilometre * (config.reference_kilometres + shift)).ln()
        };
        let global_level = level(
            config.global.euro_per_kilometre,
            config.default_shift_kilometres,
        );
        match feature {
            Feature::Intercept => (global_level, config.global.intercept_standard_deviation),
            Feature::Slope => (config.global.slope, config.global.slope_standard_deviation),
            Feature::Country(code) => {
                config
                    .country(code)
                    .map_or((0.0, spread.country), |country| {
                        let shift = config.shift_kilometres(Some(code));
                        (
                            level(country.euro_per_kilometre, shift) - global_level,
                            country.standard_deviation.unwrap_or(spread.country),
                        )
                    })
            }
            Feature::CountrySlope(code) => {
                let listed = config
                    .country(code)
                    .and_then(|country| country.standard_deviation);
                (
                    0.0,
                    listed.map_or(spread.country_slope, |sd| sd.min(spread.country_slope)),
                )
            }
            Feature::Operator(id) => (
                config.operator(id).map_or(0.0, |operator| operator.offset),
                spread.operator,
            ),
            Feature::OperatorSlope(_) => (0.0, spread.operator_slope),
            Feature::OperatorBase(_) => (0.0, spread.operator_base),
            Feature::OperatorCurve(_) => (0.0, spread.operator_curve),
            Feature::Kind(kind) => (config.kind_offsets.of(*kind), spread.kind),
            Feature::KindSlope(_) => (0.0, spread.kind_slope),
            Feature::CountryKind(..) => (0.0, spread.country_kind),
            Feature::Category(..) => (0.0, spread.category),
            Feature::Border => (0.0, spread.border),
            Feature::Base => (0.0, spread.base),
            Feature::CountryBase(_) => (0.0, spread.country_base),
            Feature::CountryCurve(_) => (0.0, spread.country_curve),
            Feature::CountryCategory(..) => (0.0, spread.country_category),
            Feature::BorderBase => (0.0, spread.border_base),
            Feature::BorderOperator(_) => (0.0, spread.border_operator),
            Feature::BandTariff(_) => (0.0, spread.band_tariff),
            Feature::RegionKind(..) => (0.0, spread.region_kind),
        }
    }

    /// Returns the terms of a run with their values.
    fn features_of(&self, summary: &RunSummary<'_>) -> Vec<(Feature, f64)> {
        // A band tariff replaces the distance curve, so its offset is the only term.
        if let PriceBase::BandTariff { id, .. } = &summary.base {
            let mut features = vec![(Feature::BandTariff(id.clone()), 1.0)];
            features.retain(|(feature, _)| self.prior_of(feature).1 > 0.0);
            return features;
        }
        let shift = self.config.shift_kilometres(summary.country.as_deref());
        let distance = ((summary.kilometres.max(0.0) + shift)
            / (self.config.reference_kilometres + shift))
            .ln();
        // The log price of `base + rate × km` lies above that of `rate × km` by about
        // `base / (rate × km)`, so a term in the inverse of the distance stands in for a base
        // fare. It is 1 at 5 km and fades to 0.1 at 95 km.
        let base = base_term(summary.kilometres);
        let mut features = vec![
            (Feature::Intercept, 1.0),
            (Feature::Slope, distance),
            (Feature::Base, base),
            (Feature::Kind(summary.kind), 1.0),
            (Feature::KindSlope(summary.kind), distance),
        ];
        if let Some(country) = &summary.country {
            features.push((Feature::Country(country.clone()), 1.0));
            features.push((Feature::CountrySlope(country.clone()), distance));
            features.push((Feature::CountryBase(country.clone()), base));
            features.push((Feature::CountryCurve(country.clone()), distance * distance));
            features.push((Feature::CountryKind(country.clone(), summary.kind), 1.0));
            features.push((
                Feature::CountryCategory(country.clone(), summary.category.clone()),
                1.0,
            ));
        }
        if !summary.operator.is_empty() {
            features.push((Feature::Operator(summary.operator.into()), 1.0));
            features.push((Feature::OperatorSlope(summary.operator.into()), distance));
            features.push((Feature::OperatorBase(summary.operator.into()), base));
            features.push((
                Feature::OperatorCurve(summary.operator.into()),
                distance * distance,
            ));
            features.push((
                Feature::Category(summary.operator.into(), summary.category.clone()),
                1.0,
            ));
        }
        if !summary.region.is_empty() {
            features.push((
                Feature::RegionKind(summary.region.clone(), summary.kind),
                1.0,
            ));
        }
        if summary.crosses_border {
            features.push((Feature::Border, 1.0));
            features.push((Feature::BorderBase, base));
            if !summary.operator.is_empty() {
                features.push((Feature::BorderOperator(summary.operator.into()), 1.0));
            }
        }
        // A term with a spread of 0 is left out of the model.
        features.retain(|(feature, _)| self.prior_of(feature).1 > 0.0);
        features
    }

    /// Returns the noise variance of a run's log price. The estimate of each group shrinks
    /// towards the one of the wider group above it: the operator towards its kind of train in
    /// its country, that towards the kind of train in every country, and that towards the
    /// prior. A level with a weight of 0 is left out.
    fn noise_variance(&self, summary: &RunSummary<'_>) -> f64 {
        let prior = &self.config.noise;
        let estimate = |group: NoiseGroup| self.noise.get(&group).copied().unwrap_or_default();
        let mut variance = prior.standard_deviation * prior.standard_deviation;
        let mut weight = prior.prior_weight;
        if prior.kind_weight > 0.0 {
            variance = estimate(NoiseGroup::Kind(summary.kind)).variance(variance, weight);
            weight = prior.kind_weight;
        }
        variance = estimate(NoiseGroup::CountryKind(
            summary.country.clone().unwrap_or_default(),
            summary.kind,
        ))
        .variance(variance, weight);
        if prior.operator_weight > 0.0 && !summary.operator.is_empty() {
            variance = estimate(NoiseGroup::Operator(summary.operator.into()))
                .variance(variance, prior.operator_weight);
        }
        variance
    }

    /// Returns the mixture noise of a fixed fare. The mixture of the operator shrinks towards the
    /// mixture of all fixed fares, and that towards the prior.
    fn mixture_of(&self, summary: &RunSummary<'_>) -> Mixture {
        let prior = &self.config.fixed_noise;
        let estimate = |group: MixtureGroup| self.mixtures.get(&group).copied().unwrap_or_default();
        let mut mixture = estimate(MixtureGroup::All).mixture(
            Mixture {
                narrow_share: prior.narrow_share,
                narrow_variance: prior.narrow_standard_deviation.powi(2),
                wide_variance: prior.wide_standard_deviation.powi(2),
            },
            prior.prior_weight,
        );
        if prior.operator_weight > 0.0 && !summary.operator.is_empty() {
            mixture = estimate(MixtureGroup::Operator(summary.operator.into()))
                .mixture(mixture, prior.operator_weight);
        }
        mixture
    }

    /// Returns the noise of a single fare of a run around the model.
    fn noise_of(&self, summary: &RunSummary<'_>) -> FareNoise {
        match summary.pricing {
            PricingClass::Fixed => FareNoise::Mixture(self.mixture_of(summary)),
            PricingClass::Dynamic => FareNoise::Normal(self.noise_variance(summary)),
        }
    }

    /// Returns the number of observations behind a term.
    fn count_of(&self, feature: &Feature) -> u32 {
        self.feature_indices
            .get(feature)
            .map_or(0, |&index| self.observation_counts[index])
    }

    /// Estimates the log price of a run from the weights alone, without the live prices of other
    /// runs, or returns `None` for an empty run.
    fn log_estimate<'a>(&self, rides: &[RideFacts<'a>]) -> Option<LogEstimate<'a>> {
        let summary = self.run_summary(rides)?;
        let mut known = Vec::new();
        let mut prior_mean = 0.0;
        let mut prior_variance = 0.0;
        for (feature, value) in self.features_of(&summary) {
            if let Some(&index) = self.feature_indices.get(&feature) {
                known.push((index, value));
            } else {
                // No observation has involved the term, so it is at its prior and independent
                // of the others.
                let (mean, standard_deviation) = self.prior_of(&feature);
                prior_mean += value * mean;
                prior_variance += value * value * standard_deviation * standard_deviation;
            }
        }
        let (known_mean, known_variance) = self.posterior.moments(&known);
        let noise = self.noise_of(&summary);
        Some(LogEstimate {
            mean: known_mean + prior_mean + summary.base.log_offset(),
            parameter_variance: known_variance + prior_variance,
            noise_variance: noise.variance(),
            noise,
            summary,
        })
    }

    /// Returns the variance of the log price between two lookups of the same route with a fixed
    /// fare of an operator. It shrinks towards the prior of `[route]`.
    fn fixed_lookup_variance(&self, operator: &str) -> f64 {
        let route_config = &self.config.route;
        self.lookup_noise
            .get(operator)
            .copied()
            .unwrap_or_default()
            .variance(
                route_config.fixed_lookup_standard_deviation.powi(2),
                route_config.lookup_prior_weight,
            )
    }

    /// Returns what the earlier live prices of the same route change in the estimate of a run.
    ///
    /// The log price of a lookup is the model's mean, plus a deviation of the route, plus a
    /// deviation of the lookup. The deviation of the route has the variance of the mean and of
    /// the noise between routes. For a fixed fare that is all of the noise, and for a dynamic fare
    /// it is the common share of it. The mean of the earlier log prices over what the model now
    /// predicts for their rides tells the deviation of the route, as in a normal model with
    /// known variances.
    fn route_adjustment(&self, estimate: &LogEstimate<'_>) -> Option<RouteAdjustment> {
        let record = self.routes.get(estimate.summary.route.as_ref()?)?;
        if record.weight <= 0.0 {
            return None;
        }
        let route_config = &self.config.route;
        let (route_variance, lookup_variance) = match estimate.summary.pricing {
            PricingClass::Fixed => (
                estimate.noise_variance,
                self.fixed_lookup_variance(estimate.summary.operator),
            ),
            PricingClass::Dynamic => (
                route_config.dynamic_common_share * estimate.noise_variance,
                (1.0 - route_config.dynamic_common_share) * estimate.noise_variance,
            ),
        };
        let prior_variance = estimate.parameter_variance + route_variance;
        if prior_variance <= 0.0 {
            return None;
        }
        let facts: Vec<RideFacts<'_>> = record.rides.iter().map(StoredRide::facts).collect();
        let earlier = self.log_estimate(&facts)?;
        let residual = record.log_price_sum / record.weight - earlier.mean;
        let gain =
            record.weight * prior_variance / (record.weight * prior_variance + lookup_variance);
        Some(RouteAdjustment {
            shift: gain * residual,
            remaining_share: 1.0 - gain,
            lookup_variance,
            lookups: record.lookups,
        })
    }

    /// Returns what the live price of another run on the same day changes in the estimate of a
    /// run, when the two ride some of the same trains. Of all such runs, the one that shares the
    /// most distance counts.
    ///
    /// Fares of a train and a day move together, because the saver fares of a train sell out
    /// together. The noise of a fare around the model therefore has a part that two runs on the
    /// same trains have in common. The part grows with the share of their distance that rides the
    /// same trains, and the covariance of the two noises is that share of the common part of
    /// their variances. The other run's residual, the log of its live price over what the model
    /// now predicts for it, then tells the mean of this run's noise. It also takes away the part
    /// of the variance that the covariance explains.
    fn shared_adjustment(
        &self,
        rides: &[RideFacts<'_>],
        estimate: &LogEstimate<'_>,
    ) -> Option<SharedAdjustment> {
        let common_share = self.config.shared_trains.common_share;
        let date = rides.first()?.date?;
        let own_kilometres = estimate.summary.kilometres;
        if common_share <= 0.0 || own_kilometres <= 0.0 {
            return None;
        }
        let mut best: Option<(f64, &LiveRun, Vec<SmolStr>)> = None;
        for run in self.live_runs.iter().filter(|run| run.date == date) {
            let run_kilometres: f64 = run.rides.iter().map(|ride| ride.kilometres).sum();
            if run_kilometres <= 0.0 {
                continue;
            }
            let mut overlap = 0.0;
            let mut trains = Vec::new();
            for ride in rides.iter().filter(|ride| !ride.train.is_empty()) {
                if let Some(other) = run.rides.iter().find(|other| other.train == ride.train) {
                    overlap += ride.distance_kilometres * other.kilometres;
                    trains.push(SmolStr::from(ride.train));
                }
            }
            let share = overlap / (run_kilometres * own_kilometres);
            // A later run wins a tie, because the live runs are in the order they were learned.
            if share > 0.0 && best.as_ref().is_none_or(|&(most, ..)| share >= most) {
                best = Some((share, run, trains));
            }
        }
        let (share, run, trains) = best?;
        let other_facts: Vec<RideFacts<'_>> = run.rides.iter().map(StoredRide::facts).collect();
        let other = self.log_estimate(&other_facts)?;
        let residual = run.log_price - other.mean;
        let covariance =
            share.min(1.0) * common_share * (estimate.noise_variance * other.noise_variance).sqrt();
        let gain = covariance / (other.noise_variance + other.parameter_variance);
        Some(SharedAdjustment {
            shift: gain * residual,
            noise_reduction: gain * covariance,
            trains,
        })
    }

    /// Estimates the lowest fare of a run, or returns `None` for an empty run.
    ///
    /// Earlier live prices of the same route come first. Only a run without them leans on the
    /// live price of a run on the same trains and day, because the prices of a route already
    /// hold that price.
    pub fn estimate(&self, rides: &[RideFacts<'_>]) -> Option<PriceEstimate> {
        let log = self.log_estimate(rides)?;
        let parameter_variance = log.parameter_variance;
        let (mean, noise, route_lookups, shared_trains) = if let Some(route) =
            self.route_adjustment(&log)
        {
            // The earlier prices leave a share of the variance of the mean and of the noise
            // between routes. The noise of the lookup stays. The spread below adds the
            // variance of the mean again, so it is taken off here.
            let route_share = match log.summary.pricing {
                PricingClass::Fixed => 1.0,
                PricingClass::Dynamic => self.config.route.dynamic_common_share,
            };
            let remaining = route.remaining_share;
            let noise = log.noise.map_variances(|variance| {
                remaining * (parameter_variance + route_share * variance) + route.lookup_variance
                    - parameter_variance
            });
            (log.mean + route.shift, noise, route.lookups, Vec::new())
        } else if let Some(adjustment) = self.shared_adjustment(rides, &log) {
            let reduction = adjustment.noise_reduction;
            let noise = log.noise.map_variances(|variance| {
                variance * (1.0 - reduction / log.noise_variance.max(f64::MIN_POSITIVE))
            });
            (log.mean + adjustment.shift, noise, 0, adjustment.trains)
        } else {
            (log.mean, log.noise, 0, Vec::new())
        };
        let spread = match noise {
            FareNoise::Normal(variance) => {
                (parameter_variance + variance).max(0.0).sqrt() * self.interval_half_width
            }
            FareNoise::Mixture(mixture) => mixture
                .map_variances(|variance| (parameter_variance + variance).max(f64::MIN_POSITIVE))
                .half_width(self.config.interval_share),
        };
        let summary = log.summary;
        Some(PriceEstimate {
            median: mean.exp(),
            low: (mean - spread).exp(),
            high: (mean + spread).exp(),
            kind: summary.kind,
            operator_observations: self.count_of(&Feature::Operator(summary.operator.into())),
            country_observations: summary.country.as_ref().map_or(0, |country| {
                self.count_of(&Feature::Country(country.clone()))
            }),
            country: summary.country,
            shared_trains,
            pricing: summary.pricing,
            route_lookups,
        })
    }

    /// Returns the pricing class of a train from its operator and its category.
    pub fn pricing_of(&self, operator: &str, category: &str) -> PricingClass {
        self.config.pricing_of(operator, category)
    }

    /// Prices a run as a range, or returns `None` for an empty run.
    pub fn price(&self, rides: &[RideFacts<'_>]) -> Option<Price> {
        let estimate = self.estimate(rides)?;
        let kilometres: f64 = rides.iter().map(|ride| ride.distance_kilometres).sum();
        let operator = rides
            .iter()
            .max_by(|a, b| a.distance_kilometres.total_cmp(&b.distance_kilometres))
            .map(|ride| ride.operator)
            .unwrap_or_default();
        let basis = if estimate.operator_observations > 0 {
            format!(
                "It has learned from {} of {operator}.",
                live_price_count_text(estimate.operator_observations)
            )
        } else if estimate.country_observations > 0 {
            format!(
                "It has no live prices of this operator yet and learned from {} in its country.",
                live_price_count_text(estimate.country_observations)
            )
        } else {
            "It has no live prices for this country yet, so the range is wide.".to_owned()
        };
        let basis = if estimate.route_lookups > 0 {
            format!(
                "{basis} It also leans on {} of this route.",
                live_price_count_text(estimate.route_lookups)
            )
        } else if estimate.shared_trains.is_empty() {
            basis
        } else {
            format!(
                "{basis} It also leans on a live price for {} on the same day.",
                estimate.shared_trains.join(" and ")
            )
        };
        Some(Price {
            low: EuroCents::from_euro(estimate.low),
            high: EuroCents::from_euro(estimate.high),
            kind: PriceKind::Range,
            source: PriceSource {
                name: "Price model".into(),
                note: format!(
                    "An estimate of the lowest second-class fare for {kilometres:.0} km on {} \
                     trains, from a model that learns from the live prices the app sees. {basis} \
                     About {:.0} in 10 fares fall inside the range.",
                    estimate.kind.text(),
                    self.config.interval_share * 10.0,
                )
                .into(),
                as_of: None,
                page: None,
            },
            original: None,
        })
    }

    /// Returns the index of a term, adding it at its prior when no observation has involved it.
    fn index_of(&mut self, feature: Feature) -> usize {
        if let Some(&index) = self.feature_indices.get(&feature) {
            return index;
        }
        let (mean, standard_deviation) = self.prior_of(&feature);
        let index = self.posterior.add_weight(mean, standard_deviation);
        self.observation_counts.push(0);
        self.feature_indices.insert(feature, index);
        index
    }

    /// Forgets old observations up to a day: the posterior moves towards the prior by the share
    /// of the half life that passed since the day it holds for. A day before that changes
    /// nothing.
    pub fn advance_to(&mut self, day: NaiveDate) {
        let Some(current_day) = self.current_day else {
            self.current_day = Some(day);
            return;
        };
        if day <= current_day {
            return;
        }
        // Whole days fit in an `f64` exactly.
        #[expect(clippy::cast_precision_loss)]
        let days = (day - current_day).num_days() as f64;
        let data_weight = 0.5_f64.powf(days / self.config.half_life_days);
        self.posterior.decay(data_weight);
        for noise in self.noise.values_mut() {
            noise.squared_residuals *= data_weight;
            noise.weight *= data_weight;
        }
        for mixture in self.mixtures.values_mut() {
            mixture.narrow_weight *= data_weight;
            mixture.narrow_squared_residuals *= data_weight;
            mixture.wide_weight *= data_weight;
            mixture.wide_squared_residuals *= data_weight;
        }
        for noise in self.lookup_noise.values_mut() {
            noise.squared_residuals *= data_weight;
            noise.weight *= data_weight;
        }
        for record in self.routes.values_mut() {
            record.weight *= data_weight;
            record.log_price_sum *= data_weight;
        }
        self.current_day = Some(day);
        // A run that left before this day can no longer inform the estimate of a run to buy.
        self.live_runs.retain(|run| run.date >= day);
    }

    /// Learns from a live price. Returns whether the model used it. It leaves out prices that
    /// are close to zero and runs without rides.
    pub fn observe(&mut self, observation: &PriceObservation) -> bool {
        let euro = observation.price.euro();
        let rides: Vec<RideFacts<'_>> = observation
            .run
            .rides
            .iter()
            .map(RideFacts::of_description)
            .collect();
        if euro < LOWEST_OBSERVED_EURO {
            return false;
        }
        let Some(summary) = self.run_summary(&rides) else {
            return false;
        };
        // A saver fare on a train of the fixed class is not the tariff price. It counts with the
        // noise of a dynamic fare, and the route memory does not keep it.
        let observed_pricing = match (summary.pricing, observation.fare_kind) {
            (PricingClass::Fixed, FareKind::Saver) => PricingClass::Dynamic,
            (pricing, _) => pricing,
        };
        let groups = noise_groups(&summary);
        let noise_variance = self.noise_variance(&summary);
        let mixture = self.mixture_of(&summary);
        let features = self.features_of(&summary);
        self.advance_to(observation.looked_up_on);
        let sparse: Vec<(usize, f64)> = features
            .into_iter()
            .map(|(feature, value)| (self.index_of(feature), value))
            .collect();
        let log_price = euro.ln();
        // The terms learn the part of the log price above the base.
        let base_offset = summary.base.log_offset();
        let (predicted, parameter_variance) = self.posterior.moments(&sparse);
        let predicted = predicted + base_offset;
        let residual = log_price - predicted;
        // The largest squared residual that counts in full.
        let limit = self.config.outlier_limit.powi(2) * (noise_variance + parameter_variance);
        let squared_residual = residual * residual;
        let effective_variance = match observed_pricing {
            // A fixed fare counts with the variance of the part of the mixture that explains
            // it, as in one step of iteratively reweighted least squares. A miss then moves the
            // weights little, and a hit moves them as a precise price should.
            PricingClass::Fixed => {
                let narrow = mixture
                    .map_variances(|variance| variance + parameter_variance)
                    .narrow_responsibility(residual);
                1.0 / (narrow / mixture.narrow_variance + (1.0 - narrow) / mixture.wide_variance)
            }
            // An outlier counts as if its noise were large enough to put it at the limit.
            PricingClass::Dynamic if squared_residual > limit => {
                noise_variance * squared_residual / limit
            }
            PricingClass::Dynamic => noise_variance,
        };
        self.posterior
            .observe(&sparse, log_price - base_offset, effective_variance);
        // The noise learns from the residual after the update, which no longer carries the
        // error of a prior that the data have since corrected. That residual is smaller than the
        // noise by the share of the observation the weights took up, its leverage, so it is
        // scaled back up.
        let (updated, updated_variance) = self.posterior.moments(&sparse);
        let updated = updated + base_offset;
        let leverage = (updated_variance / effective_variance).min(0.95);
        let noise_part = (log_price - updated).powi(2) / (1.0 - leverage);
        for group in groups {
            let noise = self.noise.entry(group).or_default();
            noise.squared_residuals += noise_part.min(limit);
            noise.weight += 1.0;
        }
        if observed_pricing == PricingClass::Fixed {
            let after_update = (log_price - updated) / (1.0 - leverage).sqrt();
            let narrow = mixture.narrow_responsibility(after_update);
            let mut groups = vec![MixtureGroup::All];
            if !summary.operator.is_empty() {
                groups.push(MixtureGroup::Operator(summary.operator.into()));
            }
            for group in groups {
                let estimate = self.mixtures.entry(group).or_default();
                estimate.narrow_weight += narrow;
                estimate.narrow_squared_residuals += narrow * noise_part;
                estimate.wide_weight += 1.0 - narrow;
                estimate.wide_squared_residuals += (1.0 - narrow) * noise_part;
            }
        }
        for &(index, _) in &sparse {
            self.observation_counts[index] += 1;
        }
        self.keep_live_run(observation, log_price);
        if summary.pricing == observed_pricing {
            self.keep_route_price(&summary, observation, log_price);
        }
        true
    }

    /// Adds a live price to the record of its route, when the run names its end stations.
    fn keep_route_price(
        &mut self,
        summary: &RunSummary<'_>,
        observation: &PriceObservation,
        log_price: f64,
    ) {
        let Some(key) = RouteKey::new(
            summary.operator,
            &observation.run.from_station,
            &observation.run.to_station,
        ) else {
            return;
        };
        // The difference of a new lookup from the mean of the earlier ones has the lookup
        // variance times one plus one over their number, so it is scaled back by that factor.
        if summary.pricing == PricingClass::Fixed
            && let Some(record) = self.routes.get(&key)
            && record.weight > 0.0
        {
            let difference = log_price - record.log_price_sum / record.weight;
            let noise = self.lookup_noise.entry(key.operator.clone()).or_default();
            noise.squared_residuals += difference * difference / (1.0 + 1.0 / record.weight);
            noise.weight += 1.0;
        }
        let record = self.routes.entry(key).or_insert_with(|| RouteRecord {
            rides: Vec::new(),
            weight: 0.0,
            log_price_sum: 0.0,
            lookups: 0,
        });
        record.rides = stored_rides(observation);
        record.weight += 1.0;
        record.log_price_sum += log_price;
        record.lookups += 1;
    }

    /// Keeps the run of a live price to compare with other runs, when the app named its trains.
    /// A price for the same trains on the same day replaces the earlier one. The model keeps
    /// the latest `kept_runs` runs.
    fn keep_live_run(&mut self, observation: &PriceObservation, log_price: f64) {
        let rides = stored_rides(observation);
        if rides.iter().all(|ride| ride.train.is_empty()) {
            return;
        }
        let date = observation.run.local_departure.date();
        let same_trains = |run: &LiveRun| {
            run.date == date
                && run.rides.len() == rides.len()
                && run
                    .rides
                    .iter()
                    .zip(&rides)
                    .all(|(a, b)| a.train == b.train)
        };
        self.live_runs.retain(|run| !same_trains(run));
        self.live_runs.push(LiveRun {
            date,
            rides,
            log_price,
        });
        let kept = self.config.shared_trains.kept_runs;
        if self.live_runs.len() > kept {
            self.live_runs.drain(..self.live_runs.len() - kept);
        }
    }
}

/// Returns the rides of a live price as the model keeps them.
fn stored_rides(observation: &PriceObservation) -> Vec<StoredRide> {
    observation
        .run
        .rides
        .iter()
        .map(|ride| StoredRide {
            operator: ride.operator.clone(),
            category: ride.category.clone(),
            from_country: ride.from_country.clone(),
            to_country: ride.to_country.clone(),
            kilometres: f64::from(ride.distance_metres) / 1000.0,
            offers_berths: ride.offers_berths,
            train: ride.train.clone(),
            from_region: ride.from_region.clone(),
        })
        .collect()
}

/// Returns the value of the base fare terms for a distance in kilometres, which is 1 at 5 km
/// and fades to 0.1 at 95 km.
fn base_term(kilometres: f64) -> f64 {
    10.0 / (kilometres.max(0.0) + 5.0)
}

/// Returns the groups whose noise estimates a run feeds.
fn noise_groups(summary: &RunSummary<'_>) -> Vec<NoiseGroup> {
    let mut groups = vec![
        NoiseGroup::Kind(summary.kind),
        NoiseGroup::CountryKind(summary.country.clone().unwrap_or_default(), summary.kind),
    ];
    if !summary.operator.is_empty() {
        groups.push(NoiseGroup::Operator(summary.operator.into()));
    }
    groups
}

/// Returns a number of live prices in words, such as "1 live price" or "12 live prices".
fn live_price_count_text(count: u32) -> String {
    if count == 1 {
        "1 live price".to_owned()
    } else {
        format!("{count} live prices")
    }
}

/// Reads the observations of the seed run from the text of `price_seed.jsonl`, one JSON
/// document per line, ordered by the day of the lookup.
///
/// # Errors
///
/// Returns an error for a line that is not an observation.
pub fn seed_observations(text: &str) -> Result<Vec<PriceObservation>, FareDataError> {
    let mut observations = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str::<PriceObservation>(line).map_err(|error| {
                FareDataError::InvalidValue {
                    file: "price_seed.jsonl",
                    message: error.to_string(),
                }
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    observations.sort_by_key(|observation| observation.looked_up_on);
    Ok(observations)
}

/// Returns the value below which a standard normal variable falls with probability `p`, by the
/// rational approximation of Peter Acklam, which is accurate to about 1e-9.
fn standard_normal_quantile(p: f64) -> f64 {
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    // Below this probability, and above one minus it, the tail formula holds.
    const TAIL: f64 = 0.024_25;
    let tail = |q: f64| {
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };
    if p < TAIL {
        tail((-2.0 * p.ln()).sqrt())
    } else if p > 1.0 - TAIL {
        -tail((-2.0 * (1.0 - p).ln()).sqrt())
    } else {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    }
}

/// Returns the probability that a standard normal variable is below `x`, by the approximation
/// 7.1.26 of Abramowitz and Stegun for the error function, which is accurate to about 2e-7.
fn standard_normal_cdf(x: f64) -> f64 {
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let polynomial = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let error_function = 1.0 - polynomial * (-z * z).exp();
    if x >= 0.0 {
        f64::midpoint(1.0, error_function)
    } else {
        0.5 * (1.0 - error_function)
    }
}

/// The price model shared between the price book, which reads it, and the code that feeds it
/// live prices.
#[derive(Debug, Clone)]
pub struct SharedPriceModel(Arc<RwLock<PriceModel>>);

impl SharedPriceModel {
    /// Shares a model.
    pub fn new(model: PriceModel) -> Self {
        Self(Arc::new(RwLock::new(model)))
    }

    /// Locks the model for reading. Every write leaves the model consistent, so a poisoned
    /// lock is used as is.
    pub fn read(&self) -> RwLockReadGuard<'_, PriceModel> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Locks the model for writing.
    pub fn write(&self) -> RwLockWriteGuard<'_, PriceModel> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TicketPriceSource for SharedPriceModel {
    fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price> {
        self.read().price(run)
    }
}

impl PriceModel {
    /// Returns the posterior mean weight of a term, at its prior when no observation has
    /// involved it.
    fn mean_of(&self, feature: &Feature) -> f64 {
        self.feature_indices.get(feature).map_or_else(
            || self.prior_of(feature).0,
            |&index| self.posterior.moments(&[(index, 1.0)]).0,
        )
    }

    /// Returns the log price of one class of rides from the posterior mean of the model.
    ///
    /// The constant gathers every offset of the class, the distance gathers every slope, and
    /// the curve and the base hold the terms of an operator's own tariff. The border surcharge
    /// is left out, because the search prices a ride by the station it boards at.
    pub fn route_row(
        &self,
        operator: &str,
        category: &str,
        offers_berths: bool,
        country: Option<&str>,
    ) -> crate::price_table::PriceRow {
        let kind = self.config.kind_of(operator, category, offers_berths);
        let category: SmolStr = category.to_uppercase().into();
        let mut constant = self.mean_of(&Feature::Intercept) + self.mean_of(&Feature::Kind(kind));
        let mut distance = self.mean_of(&Feature::Slope) + self.mean_of(&Feature::KindSlope(kind));
        let mut curve = 0.0;
        let mut base = self.mean_of(&Feature::Base);
        if let Some(code) = country {
            constant += self.mean_of(&Feature::Country(code.into()))
                + self.mean_of(&Feature::CountryKind(code.into(), kind))
                + self.mean_of(&Feature::CountryCategory(code.into(), category.clone()));
            distance += self.mean_of(&Feature::CountrySlope(code.into()));
            curve += self.mean_of(&Feature::CountryCurve(code.into()));
            base += self.mean_of(&Feature::CountryBase(code.into()));
        }
        // The model gives an operator without a name no terms of its own.
        if !operator.is_empty() {
            constant += self.mean_of(&Feature::Operator(operator.into()))
                + self.mean_of(&Feature::Category(operator.into(), category));
            distance += self.mean_of(&Feature::OperatorSlope(operator.into()));
            curve += self.mean_of(&Feature::OperatorCurve(operator.into()));
            base += self.mean_of(&Feature::OperatorBase(operator.into()));
        }
        crate::price_table::PriceRow {
            constant: row_f32(constant),
            distance: row_f32(distance),
            curve: row_f32(curve),
            base: row_f32(base),
            shift: row_f32(self.config.shift_kilometres(country)),
        }
    }

    /// Returns the distance the log price divides by, in kilometres.
    pub fn reference_kilometres(&self) -> f32 {
        row_f32(self.config.reference_kilometres)
    }
}

/// Narrows a posterior weight to the `f32` the price rows hold. The narrowing loses no
/// weight that matters, because the model's prices are estimates with a wide range.
#[expect(clippy::cast_possible_truncation)]
fn row_f32(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests;
