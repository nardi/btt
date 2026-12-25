//! The one backend of the web worker, and the functions that the page calls on it.
//!
//! The page calls free functions and has no handle to the backend, so the backend is in a
//! thread local that `start` fills.

use std::rc::Rc;

use wasm_bindgen::prelude::*;

use crate::command::{Arguments, Failure};
use crate::host::Host;
use crate::state::WebBackend;

thread_local! {
    /// The backend of this worker, once `start` has run.
    static BACKEND: std::cell::RefCell<Option<Rc<WebBackend>>> = const { std::cell::RefCell::new(None) };
}

/// Starts the backend.
///
/// `send_message` receives the events of a channel as `(channel_id, json)`. `save_state` receives
/// the whole stored state as JSON whenever it changes, and `save_file` receives the name and the
/// text of a file the traveller exports. `save_leg` receives the timetable namespace, the cache key
/// and the JSON of each planned leg. `stored_state` is the text `save_state` received last, or
/// `undefined` on the first start.
///
/// # Errors
///
/// Returns a message when the stored state cannot be read.
// The glue code passes optional text by value, so the arguments cannot be references.
#[allow(clippy::needless_pass_by_value)]
#[wasm_bindgen]
pub fn start(
    send_message: js_sys::Function,
    save_state: js_sys::Function,
    save_file: js_sys::Function,
    save_leg: js_sys::Function,
    stored_state: Option<String>,
) -> Result<(), String> {
    console_error_panic_hook::set_once();
    let host = Host::new(send_message, save_state, save_file, save_leg);
    let backend = WebBackend::new(host, stored_state.as_deref())?;
    BACKEND.with(|slot| *slot.borrow_mut() = Some(Rc::new(backend)));
    Ok(())
}

/// Makes the planner use a timetable bundle, given as the bytes of the unpacked bundle file.
///
/// # Errors
///
/// Returns a message when the bytes are not a bundle this build reads.
#[wasm_bindgen]
pub fn install_bundle(bytes: &[u8]) -> Result<(), String> {
    backend()?.install_bundle(bytes)
}

/// Returns the namespace of the timetable in use, which keys the stored legs.
///
/// # Errors
///
/// Returns a message when no timetable is installed.
#[wasm_bindgen]
pub fn leg_cache_namespace() -> Result<String, String> {
    backend()?.leg_cache_namespace()
}

/// Keeps the planned legs that the page read back from the browser's storage. `entries_json` is
/// an array of objects with the cache `key` in decimal and the planned leg as JSON `result`.
///
/// # Errors
///
/// Returns a message when the entries are not an array of such objects.
#[wasm_bindgen]
pub fn load_leg_results(entries_json: &str) -> Result<(), String> {
    backend()?.load_leg_results(entries_json)
}

/// Records the manifest of the timetables on the server, or the reason the check for it failed.
///
/// # Errors
///
/// Returns a message when the backend has not started or the manifest is not valid JSON.
// The glue code passes optional text by value, so the arguments cannot be references.
#[allow(clippy::needless_pass_by_value)]
#[wasm_bindgen]
pub fn record_manifest(
    manifest_json: Option<String>,
    check_error: Option<String>,
) -> Result<(), String> {
    backend()?.record_manifest(manifest_json.as_deref(), check_error)
}

/// Runs a command and returns its result as JSON. A command that fails rejects with the error as
/// JSON.
///
/// # Errors
///
/// Rejects with the JSON of a `CommandError`, or with a plain message when the arguments or the
/// command are unknown.
// The page awaits a promise, which an async function gives it. Most commands finish at once,
// because the planner works in tasks that the event loop runs. A problem report waits for the
// planner to explain each leg.
#[wasm_bindgen]
pub async fn invoke(command: String, arguments_json: String) -> Result<String, String> {
    let backend = backend()?;
    let arguments = Arguments::parse(&arguments_json)?;
    let outcome = if command == "export_problem_report" {
        backend.export_problem_report(&arguments).await
    } else {
        backend.run(&command, &arguments)
    };
    match outcome {
        Ok(value) => Ok(value.to_string()),
        Err(Failure::Command(error)) => Err(serde_json::to_string(&error).unwrap_or_default()),
        Err(Failure::Other(message)) => Err(message),
    }
}

/// Returns the running backend.
pub(crate) fn backend() -> Result<Rc<WebBackend>, String> {
    BACKEND
        .with(|slot| slot.borrow().clone())
        .ok_or_else(|| "the backend has not started".to_owned())
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the functions that the page calls.

    use futures_util::FutureExt;

    use crate::worker::{
        backend, install_bundle, invoke, leg_cache_namespace, load_leg_results, record_manifest,
    };

    /// Every call that needs the backend fails before the page starts it.
    #[test]
    fn calls_need_a_started_backend() {
        let not_started = Err("the backend has not started".to_owned());

        assert_eq!(
            backend().err(),
            Some("the backend has not started".to_owned())
        );
        assert_eq!(install_bundle(b""), not_started);
        assert_eq!(load_leg_results("[]"), not_started);
        assert_eq!(record_manifest(None, None), not_started);
        assert_eq!(
            leg_cache_namespace(),
            Err("the backend has not started".to_owned())
        );
        let answer = invoke("list_trips".to_owned(), "{}".to_owned()).now_or_never();
        assert_eq!(answer, Some(Err("the backend has not started".to_owned())));
    }

    /// The calls of a page, which need a JavaScript host.
    #[cfg(target_arch = "wasm32")]
    mod in_a_page {
        use btt_backend::problem_report::ProblemReportView;
        use btt_model::{GeoCoordinates, TripId};
        use serde_json::{Value, json};
        use wasm_bindgen_test::wasm_bindgen_test;

        use crate::page_testing::FakePage;
        use crate::worker::{
            install_bundle, invoke, leg_cache_namespace, load_leg_results, record_manifest, start,
        };

        /// Starts the backend on the functions of a page, with the state of an earlier visit.
        fn start_on(page: &FakePage, stored_state: Option<String>) -> Result<(), String> {
            start(
                page.send_message(),
                page.save_state(),
                page.save_file(),
                page.save_leg(),
                stored_state,
            )
        }

        /// Runs a command that must succeed and returns its result.
        async fn invoke_successfully(command: &str, arguments: Value) -> Value {
            let answer = invoke(command.to_owned(), arguments.to_string())
                .await
                .unwrap();
            serde_json::from_str(&answer).unwrap()
        }

        /// The next visit of a page starts from the state that the page saved.
        #[wasm_bindgen_test]
        async fn the_next_visit_has_the_trips() {
            let page = FakePage::new();
            start_on(&page, None).unwrap();

            let arguments = json!({"name": "Poland", "startDate": "2026-07-01"});
            let trip = invoke_successfully("create_trip", arguments).await;

            let saved_state = page.received().saved_states.last().unwrap().clone();
            start_on(&page, Some(saved_state)).unwrap();
            let trips = invoke_successfully("list_trips", json!({})).await;
            assert_eq!(trips[0]["trip_id"], trip["id"]);
        }

        /// A command that fails rejects with the error as JSON, or with a plain message for a
        /// call that the page should never make.
        #[wasm_bindgen_test]
        async fn a_failed_command_rejects() {
            let page = FakePage::new();
            start_on(&page, None).unwrap();
            let trip_id = TripId::new_v7();
            let view = ProblemReportView {
                selected_place_id: None,
                map_center: GeoCoordinates::from_degrees(50.0, 20.0).unwrap(),
                map_zoom: 4.0,
            };
            let arguments = json!({"tripId": trip_id, "note": "", "view": view});

            let command_error = invoke("export_problem_report".to_owned(), arguments.to_string())
                .await
                .unwrap_err();
            let unknown = invoke("launch".to_owned(), "{}".to_owned())
                .await
                .unwrap_err();

            assert_eq!(
                serde_json::from_str::<Value>(&command_error).unwrap(),
                json!({"TripNotFound": trip_id})
            );
            assert_eq!(unknown, "the command `launch` does not exist");
        }

        /// The calls for the timetable and the stored legs check what the page gives them.
        #[wasm_bindgen_test]
        fn unreadable_data_is_an_error() {
            let page = FakePage::new();
            assert!(start_on(&page, Some("not JSON".to_owned())).is_err());
            start_on(&page, None).unwrap();

            assert!(install_bundle(b"not a bundle").is_err());
            assert!(leg_cache_namespace().is_err());
            assert!(load_leg_results("{}").is_err());
            assert_eq!(load_leg_results("[]"), Ok(()));
            assert!(record_manifest(Some("{}".to_owned()), None).is_err());
            assert_eq!(record_manifest(None, Some("offline".to_owned())), Ok(()));
        }
    }
}
