// Permits only one tab to run the backend. Each tab saves the complete state, so two backends
// would overwrite the changes of each other.

const LOCK_NAME = "btt-backend";

/** The message that asks the tab with the lock to stop. */
const RELEASE_MESSAGE = "release";

/** The time that the other tab has to save its state. After it, this tab takes the lock. */
const RELEASE_TIMEOUT_MILLISECONDS = 2000;

/**
 * Waits until this tab has the lock. A tab that opens later gets the lock from this one. `stop`
 * then runs before the other tab starts, and it saves the state that is not saved yet. `lose` runs
 * instead when the other tab did not wait, for example because this tab was suspended.
 */
export async function acquireBackendLock(
  stop: () => Promise<void>,
  lose: () => void,
): Promise<void> {
  // All browsers that iOS 15.4 and later contain have the Web Locks API.
  if (navigator.locks === undefined) {
    return;
  }
  const channel = new BroadcastChannel(LOCK_NAME);
  let release = (): void => {};
  const released = new Promise<void>((resolve) => (release = resolve));
  let acquire = (): void => {};
  const acquired = new Promise<void>((resolve) => (acquire = resolve));
  let hasLock = false;
  const hold = (): Promise<void> => {
    hasLock = true;
    acquire();
    return released;
  };

  channel.onmessage = async (event: MessageEvent<unknown>) => {
    if (hasLock && event.data === RELEASE_MESSAGE) {
      channel.close();
      await stop();
      release();
    }
  };

  const waiting = new AbortController();
  navigator.locks.request(LOCK_NAME, { signal: waiting.signal }, hold).catch(() => {
    // The request also fails when this tab stops waiting, and `hasLock` is then `false`.
    if (hasLock) {
      channel.close();
      lose();
    }
  });
  channel.postMessage(RELEASE_MESSAGE);
  const timeout = setTimeout(() => {
    waiting.abort();
    navigator.locks.request(LOCK_NAME, { steal: true }, hold).catch(() => {
      channel.close();
      lose();
    });
  }, RELEASE_TIMEOUT_MILLISECONDS);
  await acquired;
  clearTimeout(timeout);
}
