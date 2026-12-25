//! A page for the tests that run in a JavaScript host.
//!
//! The backend calls functions of the page to deliver messages and to save data. The tests of
//! several modules need such functions, and they must see what each function received. The items
//! are in a module of their own, so that no `tests` module imports from another one.

use std::cell::{Ref, RefCell};
use std::rc::Rc;

use js_sys::Function;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

use crate::host::Host;

/// What the page received, in the order of the calls.
#[derive(Default)]
pub(crate) struct ReceivedCalls {
    /// The channel ID and the JSON of each message.
    pub(crate) messages: Vec<(u32, String)>,
    /// The JSON of each saved state.
    pub(crate) saved_states: Vec<String>,
    /// The name and the contents of each saved file.
    pub(crate) saved_files: Vec<(String, JsValue)>,
    /// The namespace, the cache key and the JSON of each saved leg.
    pub(crate) saved_legs: Vec<(String, String, String)>,
}

/// The functions of a page, which record every call.
pub(crate) struct FakePage {
    /// The calls so far.
    received: Rc<RefCell<ReceivedCalls>>,
    /// Records a message.
    send_message: Closure<dyn Fn(u32, String)>,
    /// Records a state.
    save_state: Closure<dyn Fn(String)>,
    /// Records a file.
    save_file: Closure<dyn Fn(String, JsValue)>,
    /// Records a planned leg.
    save_leg: Closure<dyn Fn(String, String, String)>,
}

/// Returns a closure as the plain JavaScript function that the backend takes.
fn to_function<T: ?Sized>(closure: &Closure<T>) -> Function {
    closure.as_ref().unchecked_ref::<Function>().clone()
}

impl FakePage {
    /// Creates a page that has received nothing.
    pub(crate) fn new() -> Self {
        let received = Rc::<RefCell<ReceivedCalls>>::default();
        let messages = Rc::clone(&received);
        let states = Rc::clone(&received);
        let files = Rc::clone(&received);
        let legs = Rc::clone(&received);
        Self {
            received,
            send_message: Closure::new(move |channel_id, json| {
                messages.borrow_mut().messages.push((channel_id, json));
            }),
            save_state: Closure::new(move |json| states.borrow_mut().saved_states.push(json)),
            save_file: Closure::new(move |name, contents| {
                files.borrow_mut().saved_files.push((name, contents));
            }),
            save_leg: Closure::new(move |namespace, key, json| {
                legs.borrow_mut().saved_legs.push((namespace, key, json));
            }),
        }
    }

    /// Returns the function that receives the messages of a channel.
    pub(crate) fn send_message(&self) -> Function {
        to_function(&self.send_message)
    }

    /// Returns the function that receives the state.
    pub(crate) fn save_state(&self) -> Function {
        to_function(&self.save_state)
    }

    /// Returns the function that receives a file.
    pub(crate) fn save_file(&self) -> Function {
        to_function(&self.save_file)
    }

    /// Returns the function that receives a planned leg.
    pub(crate) fn save_leg(&self) -> Function {
        to_function(&self.save_leg)
    }

    /// Creates a host that calls the functions of this page.
    pub(crate) fn create_host(&self) -> Host {
        Host::new(
            self.send_message(),
            self.save_state(),
            self.save_file(),
            self.save_leg(),
        )
    }

    /// Returns what the page received so far.
    pub(crate) fn received(&self) -> Ref<'_, ReceivedCalls> {
        self.received.borrow()
    }

    /// Lets the event loop run until the received calls satisfy a condition.
    ///
    /// # Panics
    ///
    /// Panics when the condition does not hold after ten seconds.
    pub(crate) async fn wait_for(&self, condition: impl Fn(&ReceivedCalls) -> bool) {
        let sleep = Function::new_no_args("return new Promise(done => setTimeout(done, 10));");
        for _ in 0..1000 {
            if condition(&self.received()) {
                return;
            }
            let promise = sleep.call0(&JsValue::NULL).unwrap();
            JsFuture::from(js_sys::Promise::from(promise))
                .await
                .unwrap();
        }
        panic!("The page did not receive the expected calls.");
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the recording page.

    use js_sys::Function;
    use wasm_bindgen::JsValue;
    use wasm_bindgen_test::wasm_bindgen_test;

    use crate::page_testing::{FakePage, ReceivedCalls};

    /// A call to a function of the page is recorded.
    #[wasm_bindgen_test]
    async fn every_call_is_recorded() {
        let page = FakePage::new();
        let save_state: Function = page.save_state();

        save_state.call1(&JsValue::NULL, &"{}".into()).unwrap();

        page.wait_for(|received: &ReceivedCalls| !received.saved_states.is_empty())
            .await;
        assert_eq!(page.received().saved_states, ["{}"]);
    }
}
