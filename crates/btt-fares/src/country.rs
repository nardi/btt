//! Countries of stations, from their time zones.

/// Returns the two-letter country code for an IANA time zone that belongs to one country, or
/// `None` for zones the table does not know.
///
/// The planner stores a time zone with each station and no country. No zone in the table covers
/// two countries, so the zone names the country. A country can have several zones.
pub fn country_of_time_zone(time_zone: &str) -> Option<&'static str> {
    Some(match time_zone {
        "Europe/Vienna" => "AT",
        "Europe/Brussels" => "BE",
        "Europe/Sofia" => "BG",
        "America/Atikokan"
        | "America/Blanc-Sablon"
        | "America/Cambridge_Bay"
        | "America/Creston"
        | "America/Dawson"
        | "America/Dawson_Creek"
        | "America/Edmonton"
        | "America/Fort_Nelson"
        | "America/Glace_Bay"
        | "America/Goose_Bay"
        | "America/Halifax"
        | "America/Inuvik"
        | "America/Iqaluit"
        | "America/Moncton"
        | "America/Montreal"
        | "America/Nipigon"
        | "America/Pangnirtung"
        | "America/Rainy_River"
        | "America/Rankin_Inlet"
        | "America/Regina"
        | "America/Resolute"
        | "America/St_Johns"
        | "America/Swift_Current"
        | "America/Thunder_Bay"
        | "America/Toronto"
        | "America/Vancouver"
        | "America/Whitehorse"
        | "America/Winnipeg"
        | "America/Yellowknife" => "CA",
        "Europe/Zagreb" => "HR",
        "Europe/Prague" => "CZ",
        "Europe/Copenhagen" => "DK",
        "Europe/Tallinn" => "EE",
        "Europe/Helsinki" => "FI",
        "Europe/Paris" => "FR",
        "Europe/Berlin" | "Europe/Busingen" => "DE",
        "Europe/Athens" => "GR",
        "Europe/Budapest" => "HU",
        "Europe/Dublin" => "IE",
        "Europe/Rome" => "IT",
        "Europe/Riga" => "LV",
        "Europe/Vilnius" => "LT",
        "Europe/Luxembourg" => "LU",
        "Europe/Amsterdam" => "NL",
        "Europe/Oslo" => "NO",
        "Europe/Warsaw" => "PL",
        "Europe/Lisbon" => "PT",
        "Europe/Bucharest" => "RO",
        "Europe/Belgrade" => "RS",
        "Europe/Bratislava" => "SK",
        "Europe/Ljubljana" => "SI",
        "Europe/Madrid" => "ES",
        "Europe/Stockholm" => "SE",
        "Europe/Zurich" => "CH",
        "Europe/London" | "Europe/Belfast" => "GB",
        "America/Adak"
        | "America/Anchorage"
        | "America/Boise"
        | "America/Chicago"
        | "America/Denver"
        | "America/Detroit"
        | "America/Fort_Wayne"
        | "America/Indiana/Indianapolis"
        | "America/Indiana/Knox"
        | "America/Indiana/Marengo"
        | "America/Indiana/Petersburg"
        | "America/Indiana/Tell_City"
        | "America/Indiana/Vevay"
        | "America/Indiana/Vincennes"
        | "America/Indiana/Winamac"
        | "America/Indianapolis"
        | "America/Juneau"
        | "America/Kentucky/Louisville"
        | "America/Kentucky/Monticello"
        | "America/Los_Angeles"
        | "America/Louisville"
        | "America/Menominee"
        | "America/Metlakatla"
        | "America/New_York"
        | "America/Nome"
        | "America/North_Dakota/Beulah"
        | "America/North_Dakota/Center"
        | "America/North_Dakota/New_Salem"
        | "America/Phoenix"
        | "America/Sitka"
        | "America/Yakutat"
        | "Pacific/Honolulu" => "US",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_name_their_countries() {
        assert_eq!(country_of_time_zone("Europe/Vienna"), Some("AT"));
        assert_eq!(country_of_time_zone("Europe/London"), Some("GB"));
        assert_eq!(country_of_time_zone("America/Chicago"), Some("US"));
        assert_eq!(country_of_time_zone("America/Toronto"), Some("CA"));
        assert_eq!(country_of_time_zone("Asia/Tokyo"), None);
    }
}
