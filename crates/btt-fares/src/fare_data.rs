//! `FareData`, which contains what the data files of the repository say about prices, passes,
//! reservations and booking sites.
//!
//! The files are in `data/` and are compiled into the crate with `include_str!`.

use crate::FareDataError;
use crate::italo::ItaloStations;
use crate::night_fares::{NightFares, NightOperator};
use crate::passes::PassCatalogue;
use crate::price_model::{PriceModel, SharedPriceModel};
use crate::reservations::ReservationRules;
use crate::station_table::StationTable;
use crate::tariff::{self, BookingWindow, DistanceTariff, ExchangeRates};

/// The Interrail pass list, as it is compiled in.
const PASSES_TOML: &str = include_str!("../../../data/fares/interrail_passes.toml");
/// The Interrail rules, as they are compiled in.
const RULES_TOML: &str = include_str!("../../../data/fares/interrail_rules.toml");
/// The reservation rules, as they are compiled in.
const RESERVATIONS_TOML: &str = include_str!("../../../data/fares/interrail_reservations.toml");
/// The tariffs and the exchange rates, as they are compiled in.
const TARIFFS_TOML: &str = include_str!("../../../data/fares/tariffs.toml");
/// The Italo stations, as they are compiled in.
const ITALO_STATIONS_CSV: &str = include_str!("../../../data/fares/italo_stations.csv");
/// The Swiss stations, as they are compiled in.
const SBB_STATIONS_CSV: &str = include_str!("../../../data/fares/sbb_stations.csv");
/// The stations of the DB booking site with their EVA numbers, from the Trainline stations
/// table, as they are compiled in.
const DB_STATIONS_CSV: &str = include_str!("../../../data/fares/db_stations.csv");
/// The stations of the Trenitalia booking site with their location ids, as they are compiled in.
const TRENITALIA_STATIONS_CSV: &str = include_str!("../../../data/fares/trenitalia_stations.csv");
/// The stations of the ÖBB shop with its station numbers, as they are compiled in.
const OBB_STATIONS_CSV: &str = include_str!("../../../data/fares/obb_stations.csv");
/// The foreign stations with the UIC numbers that the SBB site takes, as they are compiled in.
const SBB_ABROAD_STATIONS_CSV: &str = include_str!("../../../data/fares/sbb_abroad_stations.csv");
/// The stations of the NS booking site with their UIC numbers, as they are compiled in.
const NS_STATIONS_CSV: &str = include_str!("../../../data/fares/ns_stations.csv");
/// The Danish stations with the UIC numbers that DSB takes, as they are compiled in.
const DSB_STATIONS_CSV: &str = include_str!("../../../data/fares/dsb_stations.csv");
/// The Swedish stations with the Samtrafiken ids that SJ takes, as they are compiled in.
const SJ_STATIONS_CSV: &str = include_str!("../../../data/fares/sj_stations.csv");
/// The stops of Snälltåget with the codes its site takes, as they are compiled in.
const SNALLTAGET_STATIONS_CSV: &str = include_str!("../../../data/fares/snalltaget_stations.csv");
/// The Hungarian stations with the codes that MÁV takes, as they are compiled in.
const MAV_STATIONS_CSV: &str = include_str!("../../../data/fares/mav_stations.csv");
/// The Spanish stations with the codes that Renfe takes, as they are compiled in.
const RENFE_STATIONS_CSV: &str = include_str!("../../../data/fares/renfe_stations.csv");
/// The train stations of RegioJet with its station ids, as they are compiled in.
const REGIOJET_STATIONS_CSV: &str = include_str!("../../../data/fares/regiojet_stations.csv");
/// The Polish stations of Koleo with the slugs its links take, as they are compiled in.
const KOLEO_STATIONS_CSV: &str = include_str!("../../../data/fares/koleo_stations.csv");
/// The stations of Eurostar with their UIC numbers, as they are compiled in.
const EUROSTAR_STATIONS_CSV: &str = include_str!("../../../data/fares/eurostar_stations.csv");
/// The booking windows, as they are compiled in.
const BOOKING_WINDOWS_TOML: &str = include_str!("../../../data/fares/booking_windows.toml");
/// The offers of the ÖBB shop for night trains, as they are compiled in.
const NIGHT_FARES_JSONL: &str = include_str!("../../../data/fares/night_fares.jsonl");
/// The offers of European Sleeper trains, as they are compiled in.
const EUROPEAN_SLEEPER_FARES_JSONL: &str =
    include_str!("../../../data/fares/european_sleeper_fares.jsonl");
/// The offers of Snälltåget night trains, as they are compiled in.
const SNALLTAGET_FARES_JSONL: &str = include_str!("../../../data/fares/snalltaget_fares.jsonl");
/// The stations of European Sleeper with the codes its booking site takes, as they are compiled in.
const EUROPEAN_SLEEPER_STATIONS_CSV: &str =
    include_str!("../../../data/fares/european_sleeper_stations.csv");

/// Everything that prices a ticket, read from the data files.
#[derive(Debug, Clone)]
pub struct FareData {
    /// The Interrail passes and their prices.
    pub passes: PassCatalogue,
    /// Which rides need a seat reservation on a pass, and for how much.
    pub reservations: ReservationRules,
    /// The model that estimates fares no other source prices, shared with the code that feeds
    /// it live prices.
    pub price_model: SharedPriceModel,
    /// The prices of night trains and of their accommodation, fitted to the offers of the ÖBB
    /// shop.
    pub night_fares: NightFares,
    /// The stations of European Sleeper with the codes its booking site takes.
    pub european_sleeper_stations: StationTable,
    /// Tariffs that price the domestic rides of one country.
    pub tariffs: Vec<DistanceTariff>,
    /// The stations of Italo with the codes of its booking site.
    pub italo_stations: ItaloStations,
    /// The Swiss stations with their UIC numbers.
    pub sbb_stations: StationTable,
    /// The stations of the DB booking site with their EVA numbers.
    pub db_stations: StationTable,
    /// The stations of the Trenitalia booking site with their location ids.
    pub trenitalia_stations: StationTable,
    /// The stations of the ÖBB shop with its station numbers.
    pub obb_stations: StationTable,
    /// The stations of the NS booking site with their UIC numbers.
    pub ns_stations: StationTable,
    /// The French, Italian and Austrian stations with the UIC numbers that the SBB site takes,
    /// which sells trips from Switzerland to these countries and French trips too.
    pub sbb_abroad_stations: StationTable,
    /// The Danish stations with the UIC numbers that DSB takes.
    pub dsb_stations: StationTable,
    /// The Swedish stations with the Samtrafiken ids that SJ takes.
    pub sj_stations: StationTable,
    /// The stops of Snälltåget with the codes its site takes.
    pub snalltaget_stations: StationTable,
    /// The Hungarian stations with the codes that MÁV takes.
    pub mav_stations: StationTable,
    /// The Spanish stations with the codes that Renfe takes.
    pub renfe_stations: StationTable,
    /// The stations of Eurostar with their UIC numbers.
    pub eurostar_stations: StationTable,
    /// The train stations of RegioJet with its station ids.
    pub regiojet_stations: StationTable,
    /// The Polish stations of Koleo with the slugs its links take.
    pub koleo_stations: StationTable,
    /// Fixed rates to euro, for when the ECB reference rates cannot be fetched.
    pub exchange_rates: ExchangeRates,
    /// How far ahead tickets can be bought, by country.
    pub booking_windows: Vec<BookingWindow>,
    /// How many outbound and inbound journeys a pass allows in the country of residence.
    pub residence_journeys_each_way: u8,
}

/// The parts of `interrail_rules.toml` that the crate reads.
#[derive(serde::Deserialize)]
struct RulesFile {
    /// The rule for the country of residence.
    residence: ResidenceRule,
}

/// Journeys a pass allows in the country of residence.
#[derive(serde::Deserialize)]
struct ResidenceRule {
    /// Journeys out of the country, and the same number into it.
    outbound_journeys: u8,
}

impl FareData {
    /// Reads the compiled-in data files.
    ///
    /// # Errors
    ///
    /// Returns an error when a file does not parse or holds an impossible value, which the tests
    /// of this crate rule out for the files in the repository.
    pub fn bundled() -> Result<Self, FareDataError> {
        let rules: RulesFile =
            toml::from_str(RULES_TOML).map_err(|source| FareDataError::Invalid {
                file: "interrail_rules.toml",
                source,
            })?;
        Ok(Self {
            passes: PassCatalogue::from_toml(PASSES_TOML)?,
            reservations: ReservationRules::from_toml(RESERVATIONS_TOML, RULES_TOML)?,
            price_model: SharedPriceModel::new(PriceModel::bundled()?),
            night_fares: NightFares::from_sources(&[
                (NightOperator::Oebb, NIGHT_FARES_JSONL),
                (NightOperator::EuropeanSleeper, EUROPEAN_SLEEPER_FARES_JSONL),
                (NightOperator::Snalltaget, SNALLTAGET_FARES_JSONL),
            ])?,
            european_sleeper_stations: StationTable::from_csv(EUROPEAN_SLEEPER_STATIONS_CSV),
            tariffs: tariff::tariffs_from_toml(TARIFFS_TOML)?,
            italo_stations: ItaloStations::from_csv(ITALO_STATIONS_CSV),
            sbb_stations: StationTable::from_csv(SBB_STATIONS_CSV),
            db_stations: StationTable::from_csv(DB_STATIONS_CSV),
            trenitalia_stations: StationTable::from_csv(TRENITALIA_STATIONS_CSV),
            obb_stations: StationTable::from_csv(OBB_STATIONS_CSV),
            ns_stations: StationTable::from_csv(NS_STATIONS_CSV),
            sbb_abroad_stations: StationTable::from_csv(SBB_ABROAD_STATIONS_CSV),
            dsb_stations: StationTable::from_csv(DSB_STATIONS_CSV),
            sj_stations: StationTable::from_csv(SJ_STATIONS_CSV),
            snalltaget_stations: StationTable::from_csv(SNALLTAGET_STATIONS_CSV),
            mav_stations: StationTable::from_csv(MAV_STATIONS_CSV),
            renfe_stations: StationTable::from_csv(RENFE_STATIONS_CSV),
            eurostar_stations: StationTable::from_csv(EUROSTAR_STATIONS_CSV),
            regiojet_stations: StationTable::from_csv(REGIOJET_STATIONS_CSV),
            koleo_stations: StationTable::from_csv(KOLEO_STATIONS_CSV),
            exchange_rates: tariff::exchange_rates(TARIFFS_TOML)?,
            booking_windows: tariff::windows_from_toml(BOOKING_WINDOWS_TOML)?,
            residence_journeys_each_way: rules.residence.outbound_journeys,
        })
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `FareData`, which reads the compiled-in data files.

    use crate::fare_data::FareData;

    /// The compiled-in data files load, with all passes and reservation rules.
    ///
    /// The app reads them at start and cannot price a ticket without them.
    #[test]
    fn the_bundled_data_files_load() {
        let data = FareData::bundled().unwrap();
        assert_eq!(data.passes.passes.len(), 10);
        assert_eq!(data.residence_journeys_each_way, 1);
        assert!(data.reservations.rules.len() > 30);
    }

    /// Every station table of a booking site has stations.
    ///
    /// The readers skip rows that do not parse. A file with a wrong column layout would give an
    /// empty table and no error.
    #[test]
    fn every_station_table_has_stations() {
        let data = FareData::bundled().unwrap();
        for table in [
            &data.european_sleeper_stations,
            &data.sbb_stations,
            &data.db_stations,
            &data.trenitalia_stations,
            &data.obb_stations,
            &data.ns_stations,
            &data.sbb_abroad_stations,
            &data.dsb_stations,
            &data.sj_stations,
            &data.snalltaget_stations,
            &data.mav_stations,
            &data.renfe_stations,
            &data.eurostar_stations,
            &data.regiojet_stations,
            &data.koleo_stations,
        ] {
            assert!(!table.stations.is_empty());
        }
        assert!(!data.italo_stations.stations.is_empty());
    }
}
