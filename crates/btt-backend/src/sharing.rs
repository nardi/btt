//! Writing a trip snapshot as a link for the web viewer or as a file.

use btt_model::{
    CommandError, LinkAlphabet, SNAPSHOT_SCHEMA_VERSION, SnapshotLinkError, StoredSnapshot, Trip,
    TripFileError, TripSnapshot, encode_snapshot_link_in,
};
use serde::Serialize;
use specta::Type;

/// Web address of the viewer, which GitHub Pages serves from the repository.
const VIEWER_URL: &str = "https://nardi.github.io/btt/";

/// Link length in characters above which some messengers cut the link.
const LONG_LINK_CHARACTERS: usize = 8 * 1024;

/// A trip written as a link for the viewer.
#[derive(Debug, Clone, Serialize, Type)]
pub struct SharedTrip {
    /// The whole web address, with the trip after the `#`.
    pub url: String,
    /// Length of the address in characters.
    pub link_characters: u32,
    /// Whether the address is long enough that some messengers cut it.
    pub long_for_messengers: bool,
    /// The same trip as the text of a QR code, written in the alphabet of the alphanumeric mode of
    /// a QR code, which keeps the code smaller than the link would. `None` when the trip is too
    /// big for it.
    pub qr: Option<QrText>,
}

/// What a QR code holds: the web address of the viewer and the trip.
#[derive(Debug, Clone, Serialize, Type)]
pub struct QrText {
    /// The web address of the viewer with the `#`, which goes in a segment of bytes.
    pub address: String,
    /// The trip, which goes in a segment of alphanumeric characters.
    pub payload: String,
}

/// What a link holds beyond the chosen journey of every leg, and how it is written. Each field
/// is one checkbox of the share dialog.
#[derive(Debug, Clone, Copy)]
// The dialog has exactly these four choices, so a struct of flags is the clearest form.
#[allow(clippy::struct_excessive_bools)]
pub struct LinkOptions {
    /// Whether the link holds the alternative journeys of every leg, which makes it about three
    /// times as long.
    pub include_alternatives: bool,
    /// Whether the link holds the price estimates of the journeys.
    pub include_prices: bool,
    /// Whether the link leaves out the names that the city dictionary cannot shorten, and the
    /// viewer then names those places by their nearest station.
    pub name_places_by_station: bool,
    /// Whether the link is written in a bigger alphabet and has less than half the characters,
    /// although a browser keeps it percent-encoded.
    pub compact: bool,
}

/// Writes a snapshot as a link for the web viewer.
///
/// The link holds the trip after the `#`, so a browser never sends it to a server. It holds no
/// traveller profiles.
///
/// # Errors
///
/// Returns an error when the trip has more journeys than a link can carry.
pub fn share_snapshot(
    snapshot: TripSnapshot,
    options: LinkOptions,
) -> Result<SharedTrip, CommandError> {
    let mut snapshot = snapshot;
    if !options.include_alternatives {
        snapshot = snapshot.chosen_journeys_only();
    }
    if !options.include_prices {
        snapshot = snapshot.without_prices();
    }
    if options.name_places_by_station {
        snapshot = snapshot.without_place_names();
    }
    let write = |alphabet| {
        encode_snapshot_link_in(&snapshot, alphabet).map_err(|error| match error {
            SnapshotLinkError::TooLarge => CommandError::TripTooLargeForLink,
            other => CommandError::Sharing {
                message: other.to_string(),
            },
        })
    };
    let alphabet = if options.compact {
        LinkAlphabet::Compact
    } else {
        LinkAlphabet::Fragment
    };
    let link = write(alphabet)?;
    let qr_link = write(LinkAlphabet::QrCode).ok();
    let url = format!("{VIEWER_URL}#{}", link.payload);
    let link_characters = u32::try_from(url.chars().count()).unwrap_or(u32::MAX);
    Ok(SharedTrip {
        long_for_messengers: url.chars().count() > LONG_LINK_CHARACTERS,
        url,
        link_characters,
        qr: qr_link.map(|qr_link| QrText {
            address: format!("{VIEWER_URL}#"),
            payload: qr_link.payload,
        }),
    })
}

/// Returns the name of the `.btt` file for a trip name.
pub fn trip_file_name(trip_name: &str) -> String {
    format!("{}.btt", file_stem(trip_name))
}

/// Writes a snapshot and the trip it was made from as the JSON text of a `.btt` file.
///
/// The viewer shows the snapshot. The app opens the trip as a new trip to edit, see
/// `trip_of_file_json`.
///
/// # Errors
///
/// Returns an error when the snapshot cannot be written as JSON.
pub fn trip_file_json(snapshot: TripSnapshot, trip: &Trip) -> Result<String, CommandError> {
    let document = StoredSnapshot::of_trip(snapshot, trip);
    serde_json::to_string(&document).map_err(|error| CommandError::Sharing {
        message: error.to_string(),
    })
}

/// The schema version of a `.btt` file, without the rest of the document.
#[derive(serde::Deserialize)]
struct SchemaVersion {
    /// See `StoredSnapshot::schema_version`.
    schema_version: u16,
}

/// Largest `.btt` file in bytes that the app reads, which is the limit of the viewer.
const MAXIMUM_TRIP_FILE_BYTES: usize = 8_000_000;

/// Reads the JSON text of a `.btt` file as a new trip with a new ID.
///
/// The trip has the settings and the picked journeys of the file. It has no travellers, because
/// the file has no traveller profiles. A file from a version that did not write the settings
/// gives the trip with default settings, and its planned journeys become picked journeys.
///
/// # Errors
///
/// Returns `CommandError::TripFileUnreadable` when the text is not a trip file, or when a newer
/// version of the app wrote it.
pub fn trip_of_file_json(contents: &str) -> Result<Trip, CommandError> {
    let unreadable = |message: String| CommandError::TripFileUnreadable { message };
    if contents.len() > MAXIMUM_TRIP_FILE_BYTES {
        return Err(unreadable("the file is too large".to_owned()));
    }
    // The version is read first, so that a file from a newer version gets a clear message even
    // when the rest of its layout changed.
    let version: SchemaVersion = serde_json::from_str(contents)
        .map_err(|_| unreadable("the file is not a trip file".to_owned()))?;
    if version.schema_version > SNAPSHOT_SCHEMA_VERSION {
        return Err(unreadable(
            TripFileError::NewerSchema(version.schema_version).to_string(),
        ));
    }
    let document: StoredSnapshot = serde_json::from_str(contents)
        .map_err(|error| unreadable(format!("the file is not a trip file ({error})")))?;
    document
        .into_editable_trip()
        .map_err(|error| unreadable(error.to_string()))
}

/// Returns a trip name as the name of a file, without the characters file systems reject.
fn file_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == ' ' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let stem = stem.trim();
    if stem.is_empty() {
        "trip".to_owned()
    } else {
        stem.to_owned()
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for sharing a trip as a link or as a file.

    use btt_model::{LegPlanningResult, SnapshotLeg, Trip, TripSnapshot, decode_snapshot_link};

    use crate::planning_testing::{
        FIRST_DAY, TIMETABLE_VERSION, create_trip_to_krakow, plan_first_leg,
    };
    use crate::sharing::{LinkOptions, QrText, SharedTrip, share_snapshot};

    /// The choices of the share dialog that keep the link short.
    const SHORT_LINK: LinkOptions = LinkOptions {
        include_alternatives: false,
        include_prices: false,
        name_places_by_station: false,
        compact: false,
    };

    /// Creates the snapshot of a trip with its planned leg.
    fn create_snapshot(trip: &Trip) -> TripSnapshot {
        let (arrival_place_id, plan) = plan_first_leg(trip);
        let leg = SnapshotLeg {
            arrival_place_id,
            result: LegPlanningResult::Found(plan),
        };
        TripSnapshot::new(trip, &[leg], FIRST_DAY, TIMETABLE_VERSION)
    }

    /// A link has the trip after the `#`, and a QR code can hold the same trip.
    #[test]
    fn a_link_has_the_trip_after_the_address_of_the_viewer() {
        let trip = create_trip_to_krakow();

        let shared: SharedTrip = share_snapshot(create_snapshot(&trip), SHORT_LINK).unwrap();

        let payload = shared
            .url
            .strip_prefix("https://nardi.github.io/btt/#")
            .unwrap();
        let snapshot = decode_snapshot_link(payload).unwrap();
        assert_eq!(snapshot.trip.name, "Poland");
        assert_eq!(snapshot.legs.len(), 1);
        assert_eq!(shared.link_characters as usize, shared.url.len());
        assert!(!shared.long_for_messengers);
        let code: QrText = shared.qr.unwrap();
        assert_eq!(code.address, "https://nardi.github.io/btt/#");
        assert!(!code.payload.is_empty());
    }

    /// A compact link has fewer characters than a link in the usual alphabet.
    #[test]
    fn a_compact_link_has_fewer_characters() {
        let trip = create_trip_to_krakow();
        let compact = LinkOptions {
            compact: true,
            ..SHORT_LINK
        };

        let usual = share_snapshot(create_snapshot(&trip), SHORT_LINK).unwrap();
        let shorter = share_snapshot(create_snapshot(&trip), compact).unwrap();

        assert!(shorter.link_characters < usual.link_characters);
    }

    /// The `.btt` files of trips.
    mod files {
        use crate::planning_testing::create_trip_to_krakow;
        use crate::sharing::tests::create_snapshot;
        use crate::sharing::{trip_file_json, trip_file_name, trip_of_file_json};

        /// A trip file opens as a new trip with the same places.
        #[test]
        fn a_trip_file_opens_as_a_new_trip() {
            let trip = create_trip_to_krakow();
            let contents = trip_file_json(create_snapshot(&trip), &trip).unwrap();

            let opened = trip_of_file_json(&contents).unwrap();

            assert_ne!(opened.id, trip.id);
            assert_eq!(opened.name, "Poland");
            assert_eq!(opened.itinerary, trip.itinerary);
        }

        /// The name of a trip file is the name of the trip.
        #[test]
        fn a_trip_file_has_the_name_of_the_trip() {
            assert_eq!(trip_file_name("Summer 2026"), "Summer 2026.btt");
        }

        /// A file name drops the characters that file systems reject.
        #[test]
        fn a_file_name_drops_the_characters_file_systems_reject() {
            assert_eq!(
                super::super::file_stem("Wien / Roma: 2026"),
                "Wien _ Roma_ 2026"
            );
            assert_eq!(super::super::file_stem("  "), "trip");
            assert_eq!(super::super::file_stem("Zürich"), "Zürich");
        }
    }

    /// The files that the app cannot open.
    mod failures {
        use btt_model::{CommandError, SNAPSHOT_SCHEMA_VERSION};

        use crate::sharing::trip_of_file_json;

        /// A text that is not a trip file is unreadable.
        #[test]
        fn a_text_that_is_not_a_trip_file_is_unreadable() {
            for contents in ["", "not json", "{}", r#"{"schema_version": 2}"#] {
                assert!(matches!(
                    trip_of_file_json(contents),
                    Err(CommandError::TripFileUnreadable { .. })
                ));
            }
        }

        /// The message for a file from a newer version of the app says that it is newer.
        #[test]
        fn a_file_from_a_newer_version_names_the_version() {
            let contents = format!(
                r#"{{"schema_version": {}, "layout": "new"}}"#,
                SNAPSHOT_SCHEMA_VERSION + 1
            );
            let Err(CommandError::TripFileUnreadable { message }) = trip_of_file_json(&contents)
            else {
                panic!("A file from a newer version must be refused.");
            };
            assert!(message.contains("newer version"), "{message}");
        }

        /// A file that is larger than the limit is unreadable.
        #[test]
        fn a_file_larger_than_the_limit_is_unreadable() {
            let contents = " ".repeat(super::super::MAXIMUM_TRIP_FILE_BYTES + 1);
            assert!(matches!(
                trip_of_file_json(&contents),
                Err(CommandError::TripFileUnreadable { .. })
            ));
        }
    }
}
