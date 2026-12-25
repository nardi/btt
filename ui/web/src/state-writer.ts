// Saves the state of the backend, one write after another.

/** The time until the next attempt after a failed write. */
const RETRY_MILLISECONDS = 5000;

/** A state that is not saved yet. */
interface UnsavedState {
  json: string;
  changeCount: number;
}

/** Saves the newest state. A state that a newer one replaces before its turn is not saved. */
export class StateWriter {
  private unsaved: UnsavedState | null = null;
  private writing: Promise<void> | null = null;
  private isStopped = false;

  constructor(
    private readonly write: (json: string) => Promise<void>,
    /** Runs after each write with the number of changes in the saved state. */
    private readonly confirm: (changeCount: number) => void,
    private readonly retryMilliseconds = RETRY_MILLISECONDS,
  ) {}

  /** Saves a state after the current write. */
  save(json: string, changeCount: number): void {
    if (this.isStopped) {
      return;
    }
    this.unsaved = { json, changeCount };
    this.writing ??= this.writeStates();
  }

  /** Accepts no new states, and waits until the last one is saved. */
  async finish(): Promise<void> {
    this.isStopped = true;
    await this.writing;
  }

  /** Drops the state that is not saved, because another tab saves its own state now. */
  stop(): void {
    this.isStopped = true;
    this.unsaved = null;
  }

  private async writeStates(): Promise<void> {
    while (this.unsaved !== null) {
      const state: UnsavedState = this.unsaved;
      this.unsaved = null;
      try {
        await this.write(state.json);
      } catch (error) {
        console.warn("could not save the state", error);
        if (!this.isStopped) {
          this.unsaved ??= state;
          await new Promise((resolve) => setTimeout(resolve, this.retryMilliseconds));
        }
        continue;
      }
      this.confirm(state.changeCount);
    }
    this.writing = null;
  }
}
