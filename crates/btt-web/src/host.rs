//! What the page provides to the module: messages, saved state, saved files and saved legs.

use btt_sync::ConnectionId;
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
    /// Sends a message to a relay.
    send_relay_message: js_sys::Function,
    /// Sets the timer for the delayed uploads.
    set_session_timer: js_sys::Function,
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
        send_relay_message: js_sys::Function,
        set_session_timer: js_sys::Function,
    ) -> Self {
        let (outbox, inbox) = unbounded();
        wasm_bindgen_futures::spawn_local(deliver_messages(inbox, send_message, save_leg));
        Self {
            save_state,
            send_relay_message,
            set_session_timer,
            save_file,
            outbox,
        }
    }

    /// Returns a handle that queues messages for the page.
    pub(crate) fn outbox(&self) -> UnboundedSender<Outgoing> {
        self.outbox.clone()
    }

    /// Gives the page the new stored state and the number of changes in it. The page confirms this
    /// number after it has saved the state.
    pub(crate) fn save_state(&self, json: &str, change_count: u32) {
        if let Err(error) = self.save_state.call2(
            &JsValue::NULL,
            &JsValue::from_str(json),
            &JsValue::from(change_count),
        ) {
            tracing::warn!(?error, "the page could not save the state");
        }
    }

    /// Gives the page a message for a relay.
    pub(crate) fn send_relay_message(&self, relay: ConnectionId, message: &str) {
        if let Err(error) = self.send_relay_message.call2(
            &JsValue::NULL,
            &JsValue::from(relay.0),
            &JsValue::from_str(message),
        ) {
            tracing::warn!(?error, "the page could not send a message to a relay");
        }
    }

    /// Tells the page in how many milliseconds it must call `run_session_timer`. `None` stops
    /// the timer.
    pub(crate) fn set_session_timer(&self, delay: Option<u32>) {
        let delay = delay.map_or(JsValue::UNDEFINED, JsValue::from);
        if let Err(error) = self.set_session_timer.call1(&JsValue::NULL, &delay) {
            tracing::warn!(?error, "the page could not set the session timer");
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
