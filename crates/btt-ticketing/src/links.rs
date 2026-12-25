//! Links to the places where tickets are sold.
//!
//! Each booking site has its own form of address. The stations of a link come from a table of
//! that site, so the link contains the codes that the site uses. A site that has no address for
//! a search gets a link to its start page, together with a `SiteSearch` that contains the
//! stations and the departure.

use std::fmt::Write as _;

use btt_fares::{ItaloStations, StationTable};
use btt_model::{AgeGroup, BookingLink, BookingLinkKind, SiteSearch, TravelClass};
use chrono::NaiveDate;

use crate::rides::RideInput;

/// The page that sells the Interrail Global Pass.
const INTERRAIL_PASS_PAGE: &str = "https://www.interrail.eu/en/interrail-passes/global-pass";

/// Returns the shop where a single ticket for a ride that starts in a country is bought. These
/// are the start pages of the shops, where the traveller enters the search.
pub(crate) fn shop_link(country: Option<&str>) -> BookingLink {
    let (label, url) = match country {
        Some("DE") => ("Open the Deutsche Bahn shop", "https://int.bahn.de/en"),
        Some("AT") => ("Open the ÖBB shop", "https://shop.oebb.at/en/"),
        Some("CH") => ("Open the SBB shop", "https://www.sbb.ch/en"),
        Some("FR") => ("Open SNCF Connect", "https://www.sncf-connect.com/en-en/"),
        Some("IT") => (
            "Open the Trenitalia shop",
            "https://www.trenitalia.com/en.html",
        ),
        Some("ES") => ("Open the Renfe shop", "https://www.renfe.com/es/en"),
        Some("NL") => ("Open the NS shop", "https://www.ns.nl/en"),
        Some("BE") => ("Open the SNCB shop", "https://www.belgiantrain.be/en"),
        Some("CZ") => ("Open the České dráhy shop", "https://www.cd.cz/en/"),
        Some("PL") => (
            "Open the PKP Intercity shop",
            "https://www.intercity.pl/en/",
        ),
        Some("HU") => ("Open the MÁV shop", "https://jegy.mav.hu/"),
        Some("SK") => ("Open the ZSSK shop", "https://predaj.zssk.sk/"),
        Some("DK") => ("Open the DSB shop", "https://www.dsb.dk/en/"),
        Some("SE") => ("Open the SJ shop", "https://www.sj.se/en"),
        Some("NO") => ("Open the Vy shop", "https://www.vy.no/en"),
        Some("GB") => ("Open National Rail", "https://www.nationalrail.co.uk/"),
        _ => ("Open Trainline", "https://www.thetrainline.com/"),
    };
    BookingLink {
        label: label.into(),
        url: url.into(),
        kind: BookingLinkKind::Search,
    }
}

/// How many travellers of each fare category a booking link asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Passengers {
    /// Adults.
    adults: u8,
    /// Young travellers.
    youth: u8,
    /// Children.
    children: u8,
    /// Seniors.
    seniors: u8,
    /// Infants.
    infants: u8,
}

impl Passengers {
    /// One traveller of an age group.
    fn one(age_group: AgeGroup) -> Self {
        let mut passengers = Self::default();
        match age_group {
            AgeGroup::Infant => passengers.infants = 1,
            AgeGroup::Child => passengers.children = 1,
            AgeGroup::Youth => passengers.youth = 1,
            AgeGroup::Adult => passengers.adults = 1,
            AgeGroup::Senior => passengers.seniors = 1,
        }
        passengers
    }
}

/// Builds the address of a search on the Italo booking site.
///
/// The parameters are `osc` and `dsc` for the station codes, `jt` for `return` or `single`, `od`
/// and `id` for the outbound and the return date as `dd/mm/yyyy`, and the number of travellers in
/// `adt`, `yng`, `chd`, `snr` and `inf`. A search with `startSearch=true` runs when the page opens.
/// A one-way search has `jt=single` and an empty `id`. Both forms come from addresses of the
/// site.
fn italo_search_url(
    origin_code: &str,
    destination_code: &str,
    outbound: NaiveDate,
    return_date: Option<NaiveDate>,
    passengers: Passengers,
) -> String {
    let date = |date: NaiveDate| date.format("%d/%m/%Y").to_string();
    let journey_type = if return_date.is_some() {
        "return"
    } else {
        "single"
    };
    let return_date = return_date.map_or_else(String::new, date);
    format!(
        "https://biglietti.italotreno.com/en/booking/ricerca-treni?osc={origin_code}&dsc={destination_code}&jt={journey_type}&od={}&id={return_date}&adt={}&yng={}&chd={}&snr={}&inf={}&pet=0&promo=&lang=en&startSearch=true",
        date(outbound),
        passengers.adults,
        passengers.youth,
        passengers.children,
        passengers.seniors,
        passengers.infants,
    )
}

/// Returns a link to the Italo search for the stations of two rides, or `None` when a station
/// is not one that Italo serves.
pub(crate) fn italo_link(
    stations: &ItaloStations,
    first: &RideInput,
    last: &RideInput,
    age_group: AgeGroup,
) -> Option<BookingLink> {
    let origin = stations.station_near(first.from_coordinates)?;
    let destination = stations.station_near(last.to_coordinates)?;
    Some(BookingLink {
        label: "Search on Italo".into(),
        url: italo_search_url(
            &origin.code,
            &destination.code,
            first.departure_date,
            None,
            Passengers::one(age_group),
        )
        .into(),
        kind: BookingLinkKind::Search,
    })
}

/// Encodes a station name for a booking link: a space is `+`, and anything that is not an ASCII
/// letter or digit or one of `-._~` is `%XX`.
fn encode_name(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b' ' => encoded.push('+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            // Writing to a string never fails.
            other => {
                let _ = write!(encoded, "%{other:02X}");
            }
        }
    }
    encoded
}

/// Returns a link to the SBB search for the stations of two rides, or `None` when a table does
/// not know its station. The departure station comes from `origin_stations` and the arrival
/// station from `destination_stations`. The link asks for the departure of the first ride, so
/// the first trip of the answer is the planned one.
pub(crate) fn sbb_link(
    origin_stations: &StationTable,
    destination_stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<BookingLink> {
    let origin = origin_stations.station_near(first.from_coordinates)?;
    let destination = destination_stations.station_near(last.to_coordinates)?;
    let url = format!(
        "https://www.sbb.ch/en?stops={}_I{}~{}_I{}&day={}&time={}&moment=dep&reduction=none",
        encode_name(&origin.name),
        origin.code,
        encode_name(&destination.name),
        destination.code,
        first.departure_date,
        first.departure_clock.format("%H_%M"),
    );
    Some(BookingLink {
        label: "Search on sbb.ch".into(),
        url: url.into(),
        kind: BookingLinkKind::Search,
    })
}

/// Encodes text for the fragment of a DB link: anything that is not an ASCII letter or digit or
/// one of `-._~` is `%XX`, including spaces.
fn encode_component(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            // Writing to a string never fails.
            other => {
                let _ = write!(encoded, "%{other:02X}");
            }
        }
    }
    encoded
}

/// Returns the traveller type of the DB site for an age group, as its numeric id.
fn db_traveller_type(age_group: AgeGroup) -> u8 {
    match age_group {
        AgeGroup::Infant => 8,
        AgeGroup::Child => 11,
        AgeGroup::Youth => 9,
        AgeGroup::Adult => 13,
        AgeGroup::Senior => 12,
    }
}

/// Returns a link to the DB search for the stations of two rides, or `None` when a station is
/// not one the table knows.
///
/// The link holds one traveller of the age group with no discount card, the class, and the
/// departure of the first ride as the search time, so the first connection the site shows is
/// the planned one. The site needs the names and the EVA numbers of the stations and nothing
/// else of their full location ids.
pub(crate) fn db_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
    class: TravelClass,
    age_group: AgeGroup,
) -> Option<BookingLink> {
    let origin = stations.station_near(first.from_coordinates)?;
    let destination = stations.station_near(last.to_coordinates)?;
    let location = |name: &str, code: &str| encode_component(&format!("A=1@O={name}@L={code}@"));
    let url = format!(
        "https://int.bahn.de/en/buchung/fahrplan/suche#sts=true&so={}&zo={}&kl={}&r={}:16:KLASSENLOS:1\
         &soid={}&zoid={}&sot=ST&zot=ST&soei={}&zoei={}&hd={}T{}:00&hza=D&hz=%5B%5D&ar=false\
         &s=true&d=false&mud=10&vm=00,01,02,03,04,05,06,07,08,09&fm=false&bp=false&dlt=false\
         &nfv=false&dltv=false",
        encode_component(&origin.name),
        encode_component(&destination.name),
        match class {
            TravelClass::First => 1,
            TravelClass::Second => 2,
        },
        db_traveller_type(age_group),
        location(&origin.name, &origin.code),
        location(&destination.name, &destination.code),
        origin.code,
        destination.code,
        first.departure_date,
        first.departure_clock.format("%H:%M"),
    );
    Some(BookingLink {
        label: "Search on bahn.de".into(),
        url: url.into(),
        kind: BookingLinkKind::Search,
    })
}

/// Returns the stations of a table for the first boarding and the last alighting station of a
/// run, or `None` when the table knows either of them not.
fn end_stations<'a>(
    stations: &'a StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(&'a btt_fares::CodedStation, &'a btt_fares::CodedStation)> {
    Some((
        stations.station_near(first.from_coordinates)?,
        stations.station_near(last.to_coordinates)?,
    ))
}

/// The largest distance in metres from a ride's end to the European Sleeper station that stands
/// in for it. The timetable can end a ride at a station the booking service does not sell, such
/// as Berlin Gesundbrunnen, which has the price of Berlin Hbf.
const SLEEPER_STAND_IN_DISTANCE_METERS: f64 = 5_000.0;

/// Returns a link to the Trenitalia search for the stations of two rides, or `None` when a
/// station is not in the table.
///
/// The link is the handoff that trenitalia.com uses to send a search to lefrecce.it, with the
/// fields in plain text: the station names, the date as `dd-mm-yyyy`, the time and the number
/// of adults and children. Opening it runs the search.
pub(crate) fn trenitalia_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
    age_group: AgeGroup,
) -> Option<BookingLink> {
    let (origin, destination) = end_stations(stations, first, last)?;
    let child = matches!(age_group, AgeGroup::Child | AgeGroup::Infant);
    let url = format!(
        "https://www.lefrecce.it/Channels.Website.WEB/website/auth/handoff?action=searchTickets\
         &lang=en&departureStation={}&arrivalStation={}&departureDate={}&departureTime={}\
         &noOfAdults={}&noOfChildren={}&tripType=on&selectedTrainType=tutti",
        encode_name(&origin.name),
        encode_name(&destination.name),
        first.departure_date.format("%d-%m-%Y"),
        encode_name(&first.departure_clock.format("%H:%M").to_string()),
        u8::from(!child),
        u8::from(child),
    );
    Some(BookingLink {
        label: "Search on lefrecce.it".into(),
        url: url.into(),
        kind: BookingLinkKind::Search,
    })
}

/// Returns a link to the ÖBB shop search for the stations of two rides, or `None` when a
/// station is not in the table. The shop takes its own station numbers and the departure time.
pub(crate) fn obb_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<BookingLink> {
    let (origin, destination) = end_stations(stations, first, last)?;
    let url = format!(
        "https://shop.oebbtickets.at/en/ticket?stationOrigEva={}&stationDestEva={}\
         &outwardDateTime={}T{}&outwardArrival=false",
        origin.code,
        destination.code,
        first.departure_date,
        first.departure_clock.format("%H:%M"),
    );
    Some(BookingLink {
        label: "Search on the ÖBB shop".into(),
        url: url.into(),
        kind: BookingLinkKind::Search,
    })
}

/// Returns a link to the Koleo search for the stations of two rides, with the search for the
/// live price, or `None` when a station is not in the table. Koleo sells the trains of PKP
/// Intercity and of most Polish regional operators, and its links take station slugs.
pub(crate) fn koleo_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    let (origin, destination) = end_stations(stations, first, last)?;
    let url = format!(
        "https://koleo.pl/rozklad-pkp/{}/{}/{}_{}/all/all",
        origin.code,
        destination.code,
        first.departure_date.format("%d-%m-%Y"),
        first.departure_clock.format("%H:%M"),
    );
    Some((
        BookingLink {
            label: "Search on koleo.pl".into(),
            url: url.into(),
            kind: BookingLinkKind::Search,
        },
        site_search(&origin.code, &destination.code, first),
    ))
}

/// Returns a link to the NS order page for a single between the stations of two rides, or
/// `None` when a station is not in the table. NS fares hold for the whole day, so the link
/// takes the date and no time.
pub(crate) fn ns_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<BookingLink> {
    let (origin, destination) = end_stations(stations, first, last)?;
    let url = format!(
        "https://www.ns.nl/en/tickets/order/buy-tickets?travelDate={}&fromUicCode={}&toUicCode={}",
        first.departure_date, origin.code, destination.code,
    );
    Some(BookingLink {
        label: "Buy on ns.nl".into(),
        url: url.into(),
        kind: BookingLinkKind::Product,
    })
}

/// Returns the search of a run on a booking site whose link does not name it, from the codes
/// of its end stations and the local departure of its first ride.
fn site_search(origin: &str, destination: &str, first: &RideInput) -> SiteSearch {
    SiteSearch {
        origin_code: origin.into(),
        destination_code: destination.into(),
        local_departure: format!(
            "{}T{}",
            first.departure_date,
            first.departure_clock.format("%H:%M")
        )
        .into(),
    }
}

/// Returns a link to the start page of a booking site with the search to run there, or `None`
/// when a station is not in the table. The sites behind these links have no link that runs a
/// search.
fn start_page_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
    label: &str,
    url: &str,
) -> Option<(BookingLink, SiteSearch)> {
    let (origin, destination) = end_stations(stations, first, last)?;
    Some((
        BookingLink {
            label: label.into(),
            url: url.into(),
            kind: BookingLinkKind::Search,
        },
        site_search(&origin.code, &destination.code, first),
    ))
}

/// Returns a link to dsb.dk for a run in Denmark, with the search to run there.
pub(crate) fn dsb_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    start_page_link(
        stations,
        first,
        last,
        "Open dsb.dk",
        "https://www.dsb.dk/en/",
    )
}

/// Returns a link to sj.se for a run in Sweden, with the search to run there.
pub(crate) fn sj_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    start_page_link(stations, first, last, "Open sj.se", "https://www.sj.se/en")
}

/// Returns a link to the booking site of European Sleeper for a run of its trains, with the search
/// for the live price, or `None` when no station of the table lies within 5 km of an end of the
/// run. A run that ends at a station the booking service does not sell is searched at the
/// nearest station it does. The link opens the search of the day of the first ride.
pub(crate) fn european_sleeper_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    let origin =
        stations.station_within(first.from_coordinates, SLEEPER_STAND_IN_DISTANCE_METERS)?;
    let destination =
        stations.station_within(last.to_coordinates, SLEEPER_STAND_IN_DISTANCE_METERS)?;
    // Two ends that share a stand-in would search a trip from a station to itself.
    if origin.code == destination.code {
        return None;
    }
    let url = format!(
        "https://booking.europeansleeper.eu/en?departureStation={}&arrivalStation={}\
         &departureDate={}&bicycleCount=0&petsCount=0&passengerTypes=72",
        origin.code, destination.code, first.departure_date,
    );
    Some((
        BookingLink {
            label: "Search on europeansleeper.eu".into(),
            url: url.into(),
            kind: BookingLinkKind::Search,
        },
        site_search(&origin.code, &destination.code, first),
    ))
}

/// Returns a link to snalltaget.se for a run of Snälltåget, with the search to run there.
pub(crate) fn snalltaget_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    start_page_link(
        stations,
        first,
        last,
        "Open snalltaget.se",
        "https://www.snalltaget.se/en",
    )
}

/// Returns a link to regiojet.com for a run of RegioJet, with the search to run there.
pub(crate) fn regiojet_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    start_page_link(
        stations,
        first,
        last,
        "Open regiojet.com",
        "https://regiojet.com/",
    )
}

/// Returns a link to the MÁV ticket shop for a run in Hungary, with the search to run there.
pub(crate) fn mav_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    start_page_link(
        stations,
        first,
        last,
        "Open jegy.mav.hu",
        "https://jegy.mav.hu/?lang=en",
    )
}

/// Returns a link to the Renfe search for a run in Spain, with the search to run there, or
/// `None` when a station is not in the table. Opening the link runs the search.
pub(crate) fn renfe_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    let (origin, destination) = end_stations(stations, first, last)?;
    let date = encode_name(&first.departure_date.format("%d/%m/%Y").to_string());
    let url = format!(
        "https://venta.renfe.com/vol/buscarTren.do?Idioma=en&Pais=UK&tipoBusqueda=autocomplete\
         &currenLocation=menuBusqueda&vengoderenfecom=SI&desOrigen={}&desDestino={}\
         &cdgoOrigen=0071%2C{origin_code}%2C{origin_code}\
         &cdgoDestino=0071%2C{destination_code}%2C{destination_code}&idiomaBusqueda=ES\
         &FechaIdaSel={date}&_fechaIdaVisual={date}&adultos_=1&ninos_=0&ninosMenores=0\
         &plazaH=false&sinEnlace=false",
        encode_name(&origin.name),
        encode_name(&destination.name),
        origin_code = origin.code,
        destination_code = destination.code,
    );
    Some((
        BookingLink {
            label: "Search on renfe.com".into(),
            url: url.into(),
            kind: BookingLinkKind::Search,
        },
        site_search(&origin.code, &destination.code, first),
    ))
}

/// Returns a link to the Eurostar search for a run of Eurostar, with the search to run there,
/// or `None` when a station is not in the table. Opening the link runs the search.
pub(crate) fn eurostar_link(
    stations: &StationTable,
    first: &RideInput,
    last: &RideInput,
) -> Option<(BookingLink, SiteSearch)> {
    let (origin, destination) = end_stations(stations, first, last)?;
    let url = format!(
        "https://www.eurostar.com/search/uk-en?adult=1&origin={}&destination={}&outbound={}",
        origin.code, destination.code, first.departure_date,
    );
    Some((
        BookingLink {
            label: "Search on eurostar.com".into(),
            url: url.into(),
            kind: BookingLinkKind::Search,
        },
        site_search(&origin.code, &destination.code, first),
    ))
}

/// Returns the search to run on the Italo site for a run of Italo, or `None` when a station is
/// not one that Italo serves.
pub(crate) fn italo_site_search(
    stations: &ItaloStations,
    first: &RideInput,
    last: &RideInput,
) -> Option<SiteSearch> {
    let origin = stations.station_near(first.from_coordinates)?;
    let destination = stations.station_near(last.to_coordinates)?;
    Some(site_search(&origin.code, &destination.code, first))
}

/// Returns the link to buy the Interrail Global Pass.
pub(crate) fn pass_link() -> BookingLink {
    BookingLink {
        label: "Buy on interrail.eu".into(),
        url: INTERRAIL_PASS_PAGE.into(),
        kind: BookingLinkKind::Product,
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the booking links, first the shops and then the searches on the
    //! booking sites. The stations are real, so each link contains the codes of its site.

    use btt_model::{BookingLinkKind, GeoCoordinates};
    use chrono::NaiveDate;

    use crate::links;
    use crate::links::{pass_link, shop_link};
    use crate::rides::RideInput;
    use crate::ticket_testing::ride;

    /// The latitude and longitude of Berlin Hbf.
    const BERLIN: (f64, f64) = (52.5256, 13.3696);

    /// The latitude and longitude of Amsterdam Centraal.
    const AMSTERDAM: (f64, f64) = (52.3791, 4.9003);

    /// Returns a ride between two positions that departs on 1 July 2026 at 08:00.
    ///
    /// The link functions do not read the countries, the category or the length of the ride.
    fn ride_between(from: (f64, f64), to: (f64, f64)) -> RideInput {
        let position =
            |(latitude, longitude)| GeoCoordinates::from_degrees(latitude, longitude).unwrap();
        let mut ride = ride(0, ("NL", "NL"), "IC", 100.0, false);
        ride.from_coordinates = position(from);
        ride.to_coordinates = position(to);
        ride
    }

    /// The shop of a ticket depends on the country in which the ride starts.
    #[test]
    fn a_known_country_has_its_own_shop() {
        assert_eq!(shop_link(Some("AT")).url, "https://shop.oebb.at/en/");
    }

    /// A country without a shop in the list, or no country, gets the same shop.
    #[test]
    fn an_unknown_country_falls_back_to_one_shop_for_all() {
        assert_eq!(shop_link(None).url, "https://www.thetrainline.com/");
        assert_eq!(shop_link(Some("LV")).kind, BookingLinkKind::Search);
    }

    /// The pass link leads to a product.
    #[test]
    fn the_pass_link_opens_the_page_of_the_global_pass() {
        let link = pass_link();
        assert_eq!(
            link.url,
            "https://www.interrail.eu/en/interrail-passes/global-pass"
        );
        assert_eq!(link.kind, BookingLinkKind::Product);
    }

    /// The capability file of the app allows the address of every link.
    ///
    /// The app can open only the addresses that the file lists.
    #[test]
    fn every_link_is_allowed_by_the_app_capability() {
        let capability = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../src-tauri/capabilities/default.json"
        ))
        .unwrap();
        let countries = [
            "DE", "AT", "CH", "FR", "IT", "ES", "NL", "BE", "CZ", "PL", "HU", "SK", "DK", "SE",
            "NO", "GB",
        ];
        let mut urls: Vec<String> = countries
            .iter()
            .map(|country| shop_link(Some(country)).url.to_string())
            .collect();
        urls.push(shop_link(None).url.to_string());
        urls.push(pass_link().url.to_string());
        urls.push("https://www.sbb.ch/en".to_owned());
        urls.push("https://int.bahn.de/en/buchung/fahrplan/suche".to_owned());
        urls.push("https://www.lefrecce.it/Channels.Website.WEB/".to_owned());
        urls.push("https://shop.oebbtickets.at/en/ticket".to_owned());
        urls.push("https://koleo.pl/rozklad-pkp/a/b/01-07-2026_08:00/all/all".to_owned());
        urls.push("https://www.ns.nl/en/tickets".to_owned());
        urls.push(links::italo_search_url(
            "RMT",
            "MC_",
            NaiveDate::MIN,
            None,
            links::Passengers::default(),
        ));
        for url in urls {
            // The capability lists patterns such as `https://shop.oebb.at/*`, which cover a host.
            let host_pattern =
                format!("{}/*", url.split('/').take(3).collect::<Vec<_>>().join("/"));
            assert!(
                capability.contains(&host_pattern),
                "{url} needs {host_pattern}"
            );
        }
    }

    /// Some sites have an address that contains the whole search.
    mod searches {
        use btt_model::{AgeGroup, BookingLinkKind, TravelClass};

        use super::{AMSTERDAM, BERLIN, ride_between};
        use crate::links::{
            db_link, eurostar_link, koleo_link, ns_link, obb_link, renfe_link, sbb_link,
            trenitalia_link,
        };
        use crate::ticket_testing::fare_data;

        /// The SBB link contains the names and codes of both stations and the departure.
        ///
        /// The two stations can come from different tables, for a ride that leaves Switzerland.
        #[test]
        fn an_sbb_link_searches_at_the_departure_of_the_ride() {
            let data = fare_data();
            let zurich_to_milan = ride_between((47.3782, 8.5392), (45.4337, 9.2390));
            let link = sbb_link(
                &data.sbb_stations,
                &data.sbb_abroad_stations,
                &zurich_to_milan,
                &zurich_to_milan,
            )
            .unwrap();
            assert_eq!(
                link.url,
                "https://www.sbb.ch/en?stops=Z%C3%BCrich+HB_I8503000~Milano+Rogoredo_I8301820&day=2026-07-01&time=08_00&moment=dep&reduction=none"
            );
        }

        /// The DB link contains the class and the traveller type besides the stations.
        #[test]
        fn a_db_link_contains_the_class_and_the_age_group() {
            let ride = ride_between(BERLIN, (53.5527, 10.0069));
            let link = db_link(
                &fare_data().db_stations,
                &ride,
                &ride,
                TravelClass::First,
                AgeGroup::Senior,
            )
            .unwrap();
            assert!(
                link.url
                    .contains("&so=Berlin%20Hbf&zo=Hamburg%20Hbf&kl=1&r=12:16:")
            );
            assert!(
                link.url
                    .contains("&soei=8011160&zoei=8002549&hd=2026-07-01T08:00:00")
            );
        }

        /// The Trenitalia link counts a child apart from the adults.
        #[test]
        fn a_trenitalia_link_counts_a_child_apart_from_adults() {
            let stations = &fare_data().trenitalia_stations;
            let ride = ride_between((44.4171, 8.9208), (44.5061, 11.3434));
            let link = trenitalia_link(stations, &ride, &ride, AgeGroup::Child).unwrap();
            assert!(link.url.contains(
                "departureStation=Genova+Piazza+Principe&arrivalStation=Bologna+Centrale"
            ));
            assert!(
                link.url.contains("&noOfAdults=0&noOfChildren=1&"),
                "{}",
                link.url
            );
        }

        /// The ÖBB link has the time of the departure, and the NS link has only its date.
        ///
        /// An NS fare is valid for the whole day, so its link leads to a product.
        #[test]
        fn obb_and_ns_links_contain_station_numbers() {
            let data = fare_data();
            let austria = ride_between((47.8116, 16.2343), (46.6156, 14.3136));
            let obb = obb_link(&data.obb_stations, &austria, &austria).unwrap();
            assert!(
                obb.url
                    .contains("stationOrigEva=8100516&stationDestEva=8100085")
            );
            assert!(obb.url.contains("outwardDateTime=2026-07-01T08:00"));
            let netherlands = ride_between(AMSTERDAM, (51.8418, 5.8517));
            let ns = ns_link(&data.ns_stations, &netherlands, &netherlands).unwrap();
            assert_eq!(
                ns.url,
                "https://www.ns.nl/en/tickets/order/buy-tickets?travelDate=2026-07-01&fromUicCode=8400058&toUicCode=8400470"
            );
            assert_eq!(ns.kind, BookingLinkKind::Product);
        }

        /// Koleo, Renfe and Eurostar links come with the search for the live price.
        #[test]
        fn some_search_links_come_with_the_site_search() {
            let data = fare_data();
            let poland = ride_between((52.4020, 16.9109), (52.2289, 21.0032));
            let (link, search) = koleo_link(&data.koleo_stations, &poland, &poland).unwrap();
            assert_eq!(
                link.url,
                "https://koleo.pl/rozklad-pkp/poznan-glowny/warszawa-centralna/01-07-2026_08:00/all/all"
            );
            assert_eq!(search.local_departure, "2026-07-01T08:00");

            let spain = ride_between((40.4060, -3.6898), (41.3789, 2.1404));
            let (link, search) = renfe_link(&data.renfe_stations, &spain, &spain).unwrap();
            assert!(link.url.contains("cdgoOrigen=0071%2C60000%2C60000"));
            assert_eq!(search.destination_code, "71801");

            let channel = ride_between((51.5319, -0.1264), (48.8802, 2.3552));
            let (link, search) =
                eurostar_link(&data.eurostar_stations, &channel, &channel).unwrap();
            assert!(link.url.contains("origin=7015400&destination=8727100"));
            assert_eq!(search.origin_code, "7015400");
        }
    }

    /// Other sites have a link to their start page, and the search is apart from the link.
    mod start_pages {
        use super::{BERLIN, ride_between};
        use crate::links::{dsb_link, mav_link, regiojet_link, sj_link, snalltaget_link};
        use crate::ticket_testing::fare_data;

        /// The link is the start page, and the site search contains the station codes.
        #[test]
        fn a_start_page_link_comes_with_the_station_codes() {
            let data = fare_data();
            let denmark = ride_between((55.6727, 12.5646), (55.4018, 10.3860));
            let (link, search) = dsb_link(&data.dsb_stations, &denmark, &denmark).unwrap();
            assert_eq!(link.url, "https://www.dsb.dk/en/");
            assert_eq!(search.origin_code, "8600626");
            assert_eq!(search.destination_code, "8600512");

            let stockholm = (59.3301, 18.0582);
            let sweden = ride_between(stockholm, (57.7089, 11.9735));
            let (link, search) = sj_link(&data.sj_stations, &sweden, &sweden).unwrap();
            assert_eq!(link.url, "https://www.sj.se/en");
            assert_eq!(search.destination_code, "740000002");

            let abroad = ride_between(stockholm, BERLIN);
            let (link, search) =
                snalltaget_link(&data.snalltaget_stations, &abroad, &abroad).unwrap();
            assert_eq!(link.url, "https://www.snalltaget.se/en");
            assert_eq!(search.destination_code, "Berlin");

            let czechia = ride_between((50.0829, 14.4356), (49.1909, 16.6125));
            let (link, search) =
                regiojet_link(&data.regiojet_stations, &czechia, &czechia).unwrap();
            assert_eq!(link.url, "https://regiojet.com/");
            assert_eq!(search.origin_code, "372825000");

            let hungary = ride_between((47.5003, 19.0839), (47.6823, 17.6344));
            let (link, search) = mav_link(&data.mav_stations, &hungary, &hungary).unwrap();
            assert_eq!(link.url, "https://jegy.mav.hu/?lang=en");
            assert_eq!(search.local_departure, "2026-07-01T08:00");
        }
    }

    /// Italo has its own station codes, which are separate from the station tables.
    mod italo {
        use btt_model::AgeGroup;
        use chrono::NaiveDate;

        use super::ride_between;
        use crate::links;
        use crate::links::{italo_link, italo_site_search};
        use crate::ticket_testing::fare_data;

        /// The link and the site search of a ride have the same Italo station codes.
        #[test]
        fn an_italo_ride_gets_a_search_with_italo_station_codes() {
            let stations = &fare_data().italo_stations;
            let ride = ride_between((45.4339, 9.2391), (41.9006, 12.5020));
            let link = italo_link(stations, &ride, &ride, AgeGroup::Adult).unwrap();
            assert!(
                link.url
                    .contains("osc=RG_&dsc=RMT&jt=single&od=01/07/2026&id=&adt=1&")
            );
            let search = italo_site_search(stations, &ride, &ride).unwrap();
            assert_eq!(search.origin_code, "RG_");
            assert_eq!(search.destination_code, "RMT");
        }

        /// The address of a return search has both dates and all traveller counts.
        #[test]
        fn the_italo_url_matches_a_return_search_of_the_site() {
            let date = |day| NaiveDate::from_ymd_opt(2026, 10, day).unwrap();
            let passengers = links::Passengers {
                adults: 1,
                youth: 1,
                children: 1,
                seniors: 1,
                infants: 0,
            };
            assert_eq!(
                links::italo_search_url("RG_", "RMT", date(16), Some(date(17)), passengers),
                "https://biglietti.italotreno.com/en/booking/ricerca-treni?osc=RG_&dsc=RMT&jt=return&od=16/10/2026&id=17/10/2026&adt=1&yng=1&chd=1&snr=1&inf=0&pet=0&promo=&lang=en&startSearch=true"
            );
        }

        /// A one-way search has an empty return date.
        #[test]
        fn a_one_way_search_has_an_empty_return_date() {
            let url = links::italo_search_url(
                "MC_",
                "NAC",
                NaiveDate::from_ymd_opt(2026, 3, 5).unwrap(),
                None,
                links::Passengers::one(AgeGroup::Senior),
            );
            assert!(url.contains("jt=single&od=05/03/2026&id=&adt=0&yng=0&chd=0&snr=1&inf=0"));
        }
    }

    /// European Sleeper sells fewer stations than the timetable has.
    mod european_sleeper {
        use super::{AMSTERDAM, BERLIN, ride_between};
        use crate::links::european_sleeper_link;
        use crate::ticket_testing::fare_data;

        /// The search of a ride uses the nearest station that the operator sells.
        #[test]
        fn a_nearby_station_stands_in_for_one_that_is_not_sold() {
            // Berlin Gesundbrunnen lies about 3 km from Berlin Hbf.
            let ride = ride_between(AMSTERDAM, (52.5489, 13.3883));
            let (link, search) =
                european_sleeper_link(&fare_data().european_sleeper_stations, &ride, &ride)
                    .unwrap();
            assert!(
                link.url
                    .starts_with("https://booking.europeansleeper.eu/en?")
            );
            assert_eq!(search.origin_code, "8400058");
            assert_eq!(search.destination_code, "8010100");
        }

        /// A ride between two ends with the same stand-in has no link.
        #[test]
        fn a_ride_with_one_stand_in_for_both_ends_has_no_link() {
            let ride = ride_between(BERLIN, (52.5489, 13.3883));
            let link = european_sleeper_link(&fare_data().european_sleeper_stations, &ride, &ride);
            assert!(link.is_none());
        }
    }

    /// Some rides have no search link.
    mod failures {
        use btt_model::AgeGroup;

        use super::ride_between;
        use crate::links::{italo_link, koleo_link, ns_link};
        use crate::ticket_testing::fare_data;

        /// A link function returns `None` when its table has no station near an end of the ride.
        #[test]
        fn a_station_that_is_not_in_the_table_gives_no_link() {
            let data = fare_data();
            let at_sea = ride_between((0.0, 0.0), (1.0, 1.0));
            assert!(ns_link(&data.ns_stations, &at_sea, &at_sea).is_none());
            assert!(koleo_link(&data.koleo_stations, &at_sea, &at_sea).is_none());
            assert!(italo_link(&data.italo_stations, &at_sea, &at_sea, AgeGroup::Adult).is_none());
        }
    }
}
