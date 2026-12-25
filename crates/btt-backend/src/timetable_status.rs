//! What the app tells the traveller about its timetable and the ones on the server.

use btt_planner::{JourneyPricer, TimetableBundleRouter};
use btt_timetable::format::BUNDLE_FORMAT_VERSION;
use btt_timetable::manifest::{ManifestEntry, TimetableManifest, last_valid_day};
use chrono::NaiveDate;
use semver::Version;
use serde::Serialize;
use specta::Type;

/// Days of validity left below which the app warns that the timetable runs out.
const WARNING_DAYS_LEFT: i32 = 14;

/// Facts about the bundle the planner loaded at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledBundle {
    /// Version of the data as `yyyymmddNN`.
    pub version: u32,
    /// First day the bundle covers.
    pub valid_from: NaiveDate,
    /// Last day the bundle covers, inclusive.
    pub valid_until: NaiveDate,
}

/// The bundle the planner uses, as the frontend shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct InstalledTimetable {
    /// Version of the data as `yyyymmddNN`.
    pub version: u32,
    /// First day the bundle covers.
    pub valid_from: NaiveDate,
    /// Last day the bundle covers, inclusive.
    pub valid_until: NaiveDate,
    /// Days from today to the last day. Negative once the bundle has expired.
    pub days_left: i32,
    /// Whether `days_left` is low enough to warn about.
    pub running_out: bool,
}

/// The newest bundle on the server, as the frontend shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct AvailableTimetable {
    /// Version of the data as `yyyymmddNN`.
    pub version: u32,
    /// Last day the bundle covers, inclusive.
    pub valid_until: NaiveDate,
    /// Size of the download in bytes.
    pub size_bytes: u32,
    /// Whether this is newer than the installed bundle, or whether none is installed.
    pub newer: bool,
    /// Whether this app can read the bundle.
    pub readable: bool,
    /// The oldest app version that reads the bundle.
    pub minimum_app_version: String,
}

/// What the app knows about its timetable and the ones on the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct TimetableStatus {
    /// The bundle the planner uses, or `None` when the app plans without one.
    pub installed: Option<InstalledTimetable>,
    /// The newest bundle on the server. `None` until a check succeeds, or when the server lists
    /// no valid bundle.
    pub available: Option<AvailableTimetable>,
    /// Whether the app checks for a newer timetable on startup.
    pub checks_enabled: bool,
    /// Why the last check failed, if it did.
    pub check_error: Option<String>,
}

/// The step of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum DownloadStage {
    /// Bytes are arriving from the server.
    Downloading,
    /// The download is complete and is being unpacked and checked.
    Unpacking,
}

/// How far a download has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub struct DownloadProgress {
    /// The step the download is in.
    pub stage: DownloadStage,
    /// Bytes received so far.
    pub received_bytes: u32,
    /// Bytes the download has in total.
    pub total_bytes: u32,
}

/// Returns whether this version of the app reads the bundle of a manifest entry.
pub fn app_can_read(entry: &ManifestEntry, app_version: &str) -> bool {
    let (Ok(app), Ok(minimum)) = (
        Version::parse(app_version),
        Version::parse(&entry.minimum_app_version),
    ) else {
        return false;
    };
    entry.format_version == BUNDLE_FORMAT_VERSION && app >= minimum
}

/// Returns the newest bundle in the manifest that still covers some day from `today` on.
pub fn newest_entry(manifest: &TimetableManifest, today: NaiveDate) -> Option<&ManifestEntry> {
    manifest
        .bundles
        .iter()
        .filter(|entry| entry.valid_until >= today)
        .max_by_key(|entry| entry.version)
}

/// Collects what the frontend shows about the timetable.
pub fn build_status(
    installed: Option<&InstalledBundle>,
    manifest: Option<&TimetableManifest>,
    inputs: StatusInputs<'_>,
) -> TimetableStatus {
    let installed_status = installed.map(|bundle| {
        let days_left =
            i32::try_from((bundle.valid_until - inputs.today).num_days()).unwrap_or(i32::MIN);
        InstalledTimetable {
            version: bundle.version,
            valid_from: bundle.valid_from,
            valid_until: bundle.valid_until,
            days_left,
            running_out: days_left < WARNING_DAYS_LEFT,
        }
    });
    let available = manifest
        .and_then(|manifest| newest_entry(manifest, inputs.today))
        .map(|entry| AvailableTimetable {
            version: entry.version,
            valid_until: entry.valid_until,
            size_bytes: u32::try_from(entry.size_bytes).unwrap_or(u32::MAX),
            newer: installed.is_none_or(|bundle| entry.version > bundle.version),
            readable: app_can_read(entry, inputs.app_version),
            minimum_app_version: entry.minimum_app_version.clone(),
        });
    TimetableStatus {
        installed: installed_status,
        available,
        checks_enabled: inputs.checks_enabled,
        check_error: inputs.check_error.map(str::to_owned),
    }
}

/// The inputs of `build_status` that do not come from the bundle or the manifest.
#[derive(Debug, Clone, Copy)]
pub struct StatusInputs<'a> {
    /// Today in UTC.
    pub today: NaiveDate,
    /// Version of this app.
    pub app_version: &'a str,
    /// Whether the check on startup is on.
    pub checks_enabled: bool,
    /// Why the last check failed, if it did.
    pub check_error: Option<&'a str>,
}

/// Returns the facts about the bundle a router plans on.
pub fn installed_bundle_of<P: JourneyPricer>(router: &TimetableBundleRouter<P>) -> InstalledBundle {
    InstalledBundle {
        version: router.bundle_version(),
        valid_from: router.validity_start(),
        valid_until: last_valid_day(router.validity_start(), router.validity_days()),
    }
}

/// A listed operator whose trains stop before the end of the timetable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct OperatorEndDate {
    /// The name the app shows to the traveller.
    pub name: String,
    /// The country of the operator's home network, as an ISO 3166 code.
    pub country: String,
    /// The last day on which one of the operator's trains departs from its first stop.
    pub last_departure_date: NaiveDate,
}

/// A timetable feed that the planner's bundle was built from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct FeedCredit {
    /// The name of the feed, such as `de_DELFI`.
    pub name: String,
    /// The license of the feed, or `unknown` when its publisher states none.
    pub license: String,
    /// The address of the feed or its terms, or an empty text when none is known.
    pub url: String,
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the timetable status that both apps show.

    use btt_timetable::format::BUNDLE_FORMAT_VERSION;
    use btt_timetable::manifest::ManifestEntry;
    use chrono::{Days, NaiveDate};

    use crate::planning_testing::{FIRST_DAY, TIMETABLE_VERSION, build_timetable_router};
    use crate::timetable_status::{
        InstalledBundle, InstalledTimetable, StatusInputs, TimetableStatus, build_status,
        installed_bundle_of,
    };

    /// Creates the inputs of a status for app version 1.0.0 that checks for timetables.
    fn create_inputs(today: NaiveDate) -> StatusInputs<'static> {
        StatusInputs {
            today,
            app_version: "1.0.0",
            checks_enabled: true,
            check_error: None,
        }
    }

    /// Creates the manifest entry of a bundle that any app from version 1.0.0 can read.
    fn create_entry(version: u32, valid_until: NaiveDate) -> ManifestEntry {
        ManifestEntry {
            version,
            format_version: BUNDLE_FORMAT_VERSION,
            valid_from: FIRST_DAY,
            valid_until,
            url: "https://example.org/bundle".into(),
            size_bytes: 1_000,
            sha256: "0".repeat(64),
            minimum_app_version: "1.0.0".into(),
        }
    }

    /// The status shows the timetable that the planner uses, with the days that are left.
    #[test]
    fn the_status_shows_the_installed_timetable() {
        let bundle: InstalledBundle = installed_bundle_of(&build_timetable_router());

        let status: TimetableStatus = build_status(Some(&bundle), None, create_inputs(FIRST_DAY));

        let installed: InstalledTimetable = status.installed.unwrap();
        assert_eq!(installed.version, TIMETABLE_VERSION);
        assert_eq!(installed.valid_from, FIRST_DAY);
        assert_eq!(installed.valid_until, FIRST_DAY + Days::new(29));
        assert_eq!(installed.days_left, 29);
        assert!(!installed.running_out);
        assert!(status.available.is_none());
        assert!(status.checks_enabled);
    }

    /// The app warns when fewer than 14 days are left.
    #[test]
    fn a_timetable_with_few_days_left_is_running_out() {
        let bundle = installed_bundle_of(&build_timetable_router());
        let running_out_after = |days| {
            let inputs = create_inputs(FIRST_DAY + Days::new(days));
            let status = build_status(Some(&bundle), None, inputs);
            status.installed.unwrap().running_out
        };

        assert!(!running_out_after(15));
        assert!(running_out_after(16));
    }

    /// The bundles that the server offers.
    mod server {
        use btt_timetable::manifest::TimetableManifest;
        use chrono::Days;

        use crate::planning_testing::{FIRST_DAY, TIMETABLE_VERSION, build_timetable_router};
        use crate::timetable_status::tests::{create_entry, create_inputs};
        use crate::timetable_status::{
            AvailableTimetable, StatusInputs, app_can_read, build_status, installed_bundle_of,
            newest_entry,
        };

        /// The newest bundle that is still valid is offered.
        #[test]
        fn the_newest_valid_bundle_is_offered() {
            let bundle = installed_bundle_of(&build_timetable_router());
            let manifest = TimetableManifest {
                bundles: vec![
                    create_entry(TIMETABLE_VERSION + 1, FIRST_DAY + Days::new(40)),
                    create_entry(TIMETABLE_VERSION + 2, FIRST_DAY + Days::new(50)),
                ],
            };

            let status = build_status(Some(&bundle), Some(&manifest), create_inputs(FIRST_DAY));

            let available: AvailableTimetable = status.available.unwrap();
            assert_eq!(available.version, TIMETABLE_VERSION + 2);
            assert_eq!(available.size_bytes, 1_000);
            assert!(available.newer);
            assert!(available.readable);
        }

        /// A bundle whose last day is past is not offered.
        #[test]
        fn an_expired_bundle_is_not_offered() {
            let manifest = TimetableManifest {
                bundles: vec![create_entry(TIMETABLE_VERSION, FIRST_DAY)],
            };

            assert!(newest_entry(&manifest, FIRST_DAY).is_some());
            assert!(newest_entry(&manifest, FIRST_DAY + Days::new(1)).is_none());
        }

        /// A bundle can be read only by the app versions that its entry allows.
        ///
        /// A version that does not parse reads no bundle.
        #[test]
        fn an_old_app_cannot_read_a_new_bundle() {
            let entry = create_entry(TIMETABLE_VERSION, FIRST_DAY);

            assert!(app_can_read(&entry, "1.0.0"));
            assert!(!app_can_read(&entry, "0.9.0"));
            assert!(!app_can_read(&entry, "unknown"));
        }

        /// The reason of a failed check is part of the status.
        #[test]
        fn a_failed_check_is_reported() {
            let inputs = StatusInputs {
                check_error: Some("The server did not answer."),
                ..create_inputs(FIRST_DAY)
            };

            let status = build_status(None, None, inputs);

            assert_eq!(
                status.check_error.as_deref(),
                Some("The server did not answer.")
            );
            assert!(status.installed.is_none());
        }
    }

    /// The other values that the apps send to the frontend.
    mod frontend {
        use serde_json::json;

        use crate::planning_testing::{FIRST_DAY, build_timetable_router};
        use crate::timetable_status::{
            DownloadProgress, DownloadStage, FeedCredit, OperatorEndDate,
        };

        /// The progress of a download names its step.
        #[test]
        fn a_download_reports_its_step_and_bytes() {
            let progress = DownloadProgress {
                stage: DownloadStage::Downloading,
                received_bytes: 10,
                total_bytes: 40,
            };

            let value = serde_json::to_value(progress).unwrap();

            let expected = json!({"stage": "Downloading", "received_bytes": 10, "total_bytes": 40});
            assert_eq!(value, expected);
        }

        /// The feeds of the timetable are credited by name and license.
        #[test]
        fn the_feeds_of_a_timetable_are_credited() {
            let router = build_timetable_router();

            let feeds: Vec<FeedCredit> = router
                .feed_attributions()
                .map(|(name, license, url)| FeedCredit {
                    name: name.to_owned(),
                    license: license.to_owned(),
                    url: url.to_owned(),
                })
                .collect();

            assert_eq!(feeds.len(), 1);
            assert_eq!(feeds[0].name, "pl_PKP");
        }

        /// An operator whose trains stop early is listed with its last day.
        #[test]
        fn an_operator_end_date_has_an_iso_date() {
            let end = OperatorEndDate {
                name: "PKP Intercity".into(),
                country: "PL".into(),
                last_departure_date: FIRST_DAY,
            };

            let value = serde_json::to_value(&end).unwrap();

            assert_eq!(value["last_departure_date"], "2026-07-01");
        }
    }
}
