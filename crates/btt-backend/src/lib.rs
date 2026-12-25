//! Backend logic that the desktop app and the web app share.
//!
//! Each app stores its trips and runs the planner itself. This crate contains the steps around
//! that work that are the same in both apps. `editing` applies a change to a trip, and it uses
//! the names that `place_naming` gives to places. `pricing` prices journeys for the planner, and
//! `tickets` plans the tickets and passes of a trip. `sharing` writes a trip as a link or a file,
//! `problem_report` collects a report and `timetable_status` describes the timetable.

pub mod editing;
pub mod place_naming;
#[cfg(test)]
mod planning_testing;
pub mod pricing;
pub mod problem_report;
pub mod sharing;
pub mod tickets;
pub mod timetable_status;

pub use editing::{PreparedEdit, prepare_edit};
pub use place_naming::{has_provisional_name, provisional_place_name};
pub use pricing::PriceBookJourneyPricer;
pub use problem_report::{
    BundleSummary, ProblemReportView, ReportSummary, ReportedLeg, TicketPlanRecord, TicketsReport,
    report_file_name, report_json, report_zip, reported_legs,
};
pub use sharing::{
    LinkOptions, QrText, SharedTrip, share_snapshot, trip_file_json, trip_file_name,
    trip_of_file_json,
};
pub use tickets::{first_traveller, plan_trip_pass_scenarios, plan_trip_tickets};
pub use timetable_status::{
    AvailableTimetable, DownloadProgress, DownloadStage, FeedCredit, InstalledBundle,
    InstalledTimetable, OperatorEndDate, StatusInputs, TimetableStatus, app_can_read, build_status,
    installed_bundle_of, newest_entry,
};
