//! What the page provides to the module: messages, saved state, saved files and saved legs.

use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures_util::StreamExt;
use wasm_bindgen::JsValue;

/// Something the module hands to the page through the queue.
pub(crate) enum Outgoing {
    /// A message for a channel of the page.
    Channel {
        /// Which channel the page created for the command.
        channel_id: u32,
        /// The message as JSON.
        json: String,
    },
    /// A planned leg, to keep in the browser's storage.
    Leg {
        /// The timetable namespace the leg was planned with.
        namespace: String,
        /// The cache key of the leg.
        key: String,
        /// The planned leg as JSON.
        json: String,
    },
}

/// The contents of a file that the page offers for download.
#[derive(Clone, Copy)]
pub(crate) enum FileContents<'a> {
    /// A JSON text, such as a trip file.
    Json(&'a str),
    /// The bytes of a ZIP archive, such as a problem report.
    Zip(&'a [u8]),
}

/// The functions of the page, and the queue that carries messages to it.
pub(crate) struct Host {
    /// Writes the stored state.
    save_state: js_sys::Function,
    /// Hands an exported file to the page.
    save_file: js_sys::Function,
    /// Sends the outgoing messages. Cheap to clone for each planning session.
    outbox: UnboundedSender<Outgoing>,
}

impl Host {
    /// Wraps the functions of the page and starts delivering queued messages.
    ///
    /// The planner's events come from tasks that must be `Send`, which a JavaScript function is
    /// not. They go through a queue instead, and a task on the event loop delivers them.
    pub(crate) fn new(
        send_message: js_sys::Function,
        save_state: js_sys::Function,
        save_file: js_sys::Function,
        save_leg: js_sys::Function,
    ) -> Self {
        let (outbox, inbox) = unbounded();
        wasm_bindgen_futures::spawn_local(deliver_messages(inbox, send_message, save_leg));
        Self {
            save_state,
            save_file,
            outbox,
        }
    }

    /// Returns a handle that queues messages for the page.
    pub(crate) fn outbox(&self) -> UnboundedSender<Outgoing> {
        self.outbox.clone()
    }

    /// Gives the page the new stored state.
    pub(crate) fn save_state(&self, json: &str) {
        if let Err(error) = self
            .save_state
            .call1(&JsValue::NULL, &JsValue::from_str(json))
        {
            tracing::warn!(?error, "the page could not save the state");
        }
    }

    /// Gives the page a file to offer for download. A JSON text reaches the page as a string,
    /// and a ZIP archive as a `Uint8Array`.
    pub(crate) fn save_file(&self, name: &str, contents: FileContents<'_>) {
        let contents = match contents {
            FileContents::Json(text) => JsValue::from_str(text),
            FileContents::Zip(bytes) => js_sys::Uint8Array::from(bytes).into(),
        };
        let arguments = js_sys::Array::of2(&JsValue::from_str(name), &contents);
        if let Err(error) = self.save_file.apply(&JsValue::NULL, &arguments) {
            tracing::warn!(?error, "the page could not save the file");
        }
    }
}

/// Passes queued messages to the page, in order.
async fn deliver_messages(
    mut inbox: UnboundedReceiver<Outgoing>,
    send: js_sys::Function,
    save_leg: js_sys::Function,
) {
    while let Some(outgoing) = inbox.next().await {
        match outgoing {
            Outgoing::Channel { channel_id, json } => {
                let arguments = js_sys::Array::of2(
                    &JsValue::from_f64(f64::from(channel_id)),
                    &JsValue::from_str(&json),
                );
                if let Err(error) = send.apply(&JsValue::NULL, &arguments) {
                    tracing::warn!(?error, "the page did not take a message");
                }
            }
            Outgoing::Leg {
                namespace,
                key,
                json,
            } => {
                let arguments = js_sys::Array::of3(
                    &JsValue::from_str(&namespace),
                    &JsValue::from_str(&key),
                    &JsValue::from_str(&json),
                );
                if let Err(error) = save_leg.apply(&JsValue::NULL, &arguments) {
                    tracing::warn!(?error, "the page could not save a planned leg");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the calls to the functions of the page. They need a JavaScript host.

    /// Calls into a page.
    #[cfg(target_arch = "wasm32")]
    mod in_a_page {
        use js_sys::Function;
        use wasm_bindgen::JsCast;
        use wasm_bindgen_test::wasm_bindgen_test;

        use crate::host::{FileContents, Host, Outgoing};
        use crate::page_testing::FakePage;

        /// A state and a file reach the page at once.
        ///
        /// A JSON file reaches the page as a string, and a ZIP archive as a `Uint8Array`.
        #[wasm_bindgen_test]
        fn states_and_files_reach_the_page() {
            let page = FakePage::new();
            let host = page.create_host();

            host.save_state(r#"{"trips":[]}"#);
            host.save_file("poland.btt", FileContents::Json("{}"));
            host.save_file("report.zip", FileContents::Zip(b"PK"));

            let received = page.received();
            assert_eq!(received.saved_states, [r#"{"trips":[]}"#]);
            let (name, contents) = &received.saved_files[0];
            assert_eq!(name, "poland.btt");
            assert_eq!(contents.as_string().as_deref(), Some("{}"));
            let (name, contents) = &received.saved_files[1];
            assert_eq!(name, "report.zip");
            let bytes = contents.dyn_ref::<js_sys::Uint8Array>().unwrap().to_vec();
            assert_eq!(bytes, b"PK");
        }

        /// Queued messages and legs reach the page later, and the messages keep their order.
        #[wasm_bindgen_test]
        async fn queued_data_reaches_the_page_in_order() {
            let page = FakePage::new();
            let host = page.create_host();
            let outbox = host.outbox();

            for json in ["1", "2"] {
                let message = Outgoing::Channel {
                    channel_id: 7,
                    json: json.to_owned(),
                };
                outbox.unbounded_send(message).unwrap();
            }
            let leg = Outgoing::Leg {
                namespace: "1".to_owned(),
                key: "2".to_owned(),
                json: "3".to_owned(),
            };
            outbox.unbounded_send(leg).unwrap();
            assert!(page.received().messages.is_empty());

            page.wait_for(|received| !received.saved_legs.is_empty())
                .await;
            let received = page.received();
            assert_eq!(
                received.messages,
                [(7, "1".to_owned()), (7, "2".to_owned())]
            );
            assert_eq!(
                received.saved_legs,
                [("1".to_owned(), "2".to_owned(), "3".to_owned())]
            );
        }

        /// A function of the page that throws does not stop the backend.
        #[wasm_bindgen_test]
        async fn a_failing_function_does_not_stop_the_messages() {
            let page = FakePage::new();
            let throwing = Function::new_no_args("throw new Error('full');");
            let host = Host::new(
                page.send_message(),
                throwing.clone(),
                throwing.clone(),
                throwing,
            );

            host.save_state("{}");
            host.save_file("poland.btt", FileContents::Json("{}"));
            for message in [
                Outgoing::Leg {
                    namespace: "1".to_owned(),
                    key: "2".to_owned(),
                    json: "3".to_owned(),
                },
                Outgoing::Channel {
                    channel_id: 7,
                    json: "1".to_owned(),
                },
            ] {
                host.outbox().unbounded_send(message).unwrap();
            }

            page.wait_for(|received| !received.messages.is_empty())
                .await;
            assert_eq!(page.received().messages, [(7, "1".to_owned())]);
        }
    }
}
