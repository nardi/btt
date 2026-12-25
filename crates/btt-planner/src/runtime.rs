//! Tasks, timers and blocking work for the planning session.
//!
//! Natively these run on Tokio. In the browser there are no threads, so tasks run on the event
//! loop of the page or worker and blocking work runs in place.

use std::future::Future;
use std::time::Duration;

use futures_util::future::{AbortHandle, Abortable};

/// A spawned task that can be stopped.
pub(crate) struct TaskHandle {
    /// Stops the task the next time it would run.
    abort_handle: AbortHandle,
}

impl TaskHandle {
    /// Starts a task that runs alongside the caller.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn spawn(task: impl Future<Output = ()> + Send + 'static) -> TaskHandle {
        let (abort_handle, registration) = AbortHandle::new_pair();
        let task = Abortable::new(task, registration);
        tokio::spawn(async move {
            // An aborted task ends with an error that nobody waits for.
            let _ = task.await;
        });
        TaskHandle { abort_handle }
    }

    /// Starts a task that runs alongside the caller. The browser runs every task on one thread, so
    /// the task does not have to be `Send`, which its timers are not.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn spawn(task: impl Future<Output = ()> + 'static) -> TaskHandle {
        let (abort_handle, registration) = AbortHandle::new_pair();
        let task = Abortable::new(task, registration);
        wasm_bindgen_futures::spawn_local(async move {
            // An aborted task ends with an error that nobody waits for.
            let _ = task.await;
        });
        TaskHandle { abort_handle }
    }

    /// Stops the task. Work that already runs on a blocking thread finishes, and its result is
    /// dropped.
    pub(crate) fn abort(&self) {
        self.abort_handle.abort();
    }
}

/// Waits for a length of time.
pub(crate) async fn sleep(duration: Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(duration).await;
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::sleep(duration).await;
}

/// Work on a blocking thread panicked or was cancelled before it returned.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockingWorkFailed;

/// Runs work that takes long enough to block an async task, such as a search of the timetable.
///
/// Natively the work runs on a thread of Tokio's blocking pool. In the browser it runs in place
/// after the event loop has had a turn, so messages that arrived meanwhile reach their handlers
/// before the work starts.
pub(crate) async fn run_blocking<T, F>(work: F) -> Result<T, BlockingWorkFailed>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    #[cfg(not(target_arch = "wasm32"))]
    {
        tokio::task::spawn_blocking(work)
            .await
            .map_err(|_| BlockingWorkFailed)
    }
    #[cfg(target_arch = "wasm32")]
    {
        gloo_timers::future::sleep(Duration::ZERO).await;
        Ok(work())
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for tasks, timers and blocking work on Tokio.

    use std::time::Duration;

    use tokio::sync::oneshot;
    use tokio::time::Instant;

    use crate::runtime::{TaskHandle, run_blocking, sleep};

    /// A spawned task runs next to its caller, and `sleep` waits for the given time.
    #[tokio::test(start_paused = true)]
    async fn a_spawned_task_runs_after_its_wait() {
        let (sender, receiver) = oneshot::channel();
        let start = Instant::now();
        let _task = TaskHandle::spawn(async move {
            sleep(Duration::from_mins(1)).await;
            sender.send(start.elapsed()).unwrap();
        });
        assert!(receiver.await.unwrap() >= Duration::from_mins(1));
    }

    /// Blocking work returns its value to the async caller.
    #[tokio::test]
    async fn blocking_work_returns_its_value() {
        assert_eq!(run_blocking(|| 6 * 7).await.unwrap(), 42);
    }

    /// Tasks and work that do not finish.
    mod failures {
        use std::time::Duration;

        use tokio::sync::oneshot;

        use crate::runtime::{BlockingWorkFailed, TaskHandle, run_blocking, sleep};

        /// `abort` drops a task that waits, so the task never reaches its end.
        #[tokio::test(start_paused = true)]
        async fn an_aborted_task_does_not_finish() {
            let (sender, receiver) = oneshot::channel();
            let task = TaskHandle::spawn(async move {
                sleep(Duration::from_mins(1)).await;
                sender.send(()).unwrap();
            });
            task.abort();
            assert!(receiver.await.is_err());
        }

        /// A panic in blocking work returns `BlockingWorkFailed`.
        ///
        /// The planner then answers that the backend is unavailable and does not panic itself.
        #[tokio::test]
        async fn a_panic_in_blocking_work_is_an_error() {
            let result = run_blocking(|| -> u32 { panic!("The work panics on purpose.") }).await;
            assert!(matches!(result, Err(BlockingWorkFailed)));
        }
    }
}
