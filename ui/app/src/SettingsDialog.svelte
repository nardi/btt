<script lang="ts">
  // The settings of the app and the actions that do not belong to one trip.
  import { commands, type RestoreSummary } from "@btt/shared/bindings";
  import CurrencySelect from "@btt/shared/components/CurrencySelect.svelte";
  import ThemeSwitch from "@btt/shared/components/ThemeSwitch.svelte";
  import { currency, isCurrencyCode, setMainCurrency } from "@btt/shared/currency.svelte";
  import { setThemeChoice, theme } from "@btt/shared/theme.svelte";

  import Dialog from "./Dialog.svelte";
  import { commandErrorMessage } from "./tauri-trip-source.svelte";

  let {
    pairedDeviceCount,
    onImport,
    onPair,
    onAbout,
    onRestored,
    onClose,
  }: {
    /** The number of paired devices, or `null` when the app cannot pair devices. */
    pairedDeviceCount: number | null;
    /** Stores the text of a `.btt` file as a new trip. */
    onImport: (contents: string) => void;
    /** Opens the dialog that lists the paired devices and pairs another one. */
    onPair: () => void;
    /** Opens the about screen. */
    onAbout: () => void;
    /** Reloads the data that a restore can change. */
    onRestored: () => Promise<void>;
    onClose: () => void;
  } = $props();

  /** The hidden file field that the import button opens. */
  let tripInput: HTMLInputElement | undefined = $state();
  /** The hidden file field that the restore button opens. */
  let backupInput: HTMLInputElement | undefined = $state();
  /** The result of the last backup or restore, or `null` before the first one. */
  let outcome: { message: string; failed: boolean } | null = $state(null);

  /** Returns the text of the picked file and empties the field, so that it can be picked again. */
  async function readPickedFile(input: HTMLInputElement): Promise<string | null> {
    const file = input.files?.[0];
    input.value = "";
    return file === undefined ? null : await file.text();
  }

  async function importPickedTrip(input: HTMLInputElement) {
    const contents = await readPickedFile(input);
    if (contents !== null) {
      onImport(contents);
    }
  }

  async function saveBackup() {
    const result = await commands.exportBackup({
      currency: currency.code,
      theme: theme.choice === "system" ? null : theme.choice,
    });
    if (result.status === "error") {
      outcome = { message: commandErrorMessage(result.error), failed: true };
    } else if (result.data !== null) {
      outcome = { message: `Saved ${result.data}.`, failed: false };
    }
  }

  /** Returns a sentence that says what a restore changed. */
  function describeRestore(summary: RestoreSummary): string {
    const count = (number: number, noun: string) => `${number} ${noun}${number === 1 ? "" : "s"}`;
    const added = `Added ${count(summary.added_trips, "trip")} and ${count(summary.added_travellers, "traveller profile")}.`;
    return summary.kept_trips === 0
      ? added
      : `${added} Kept ${count(summary.kept_trips, "trip")} that this device already has.`;
  }

  async function restorePickedBackup(input: HTMLInputElement) {
    const contents = await readPickedFile(input);
    if (contents === null) {
      return;
    }
    const result = await commands.restoreBackup(contents);
    // A restore that fails part of the way can leave some entries, so the data reloads anyway.
    await onRestored();
    if (result.status === "error") {
      outcome = { message: commandErrorMessage(result.error), failed: true };
      return;
    }
    const settings = result.data.settings;
    if (isCurrencyCode(settings.currency)) {
      setMainCurrency(settings.currency);
    }
    setThemeChoice(settings.theme === "light" || settings.theme === "dark" ? settings.theme : "system");
    outcome = { message: describeRestore(result.data), failed: false };
  }
</script>

<Dialog title="Settings" {onClose}>
  <div class="setting">
    <span>Main currency</span>
    <CurrencySelect />
  </div>
  <div class="setting">
    <span>Theme</span>
    <ThemeSwitch written />
  </div>
  {#if pairedDeviceCount !== null}
    <div class="setting">
      <span>Other devices</span>
      <button type="button" onclick={onPair}>
        {pairedDeviceCount > 0 ? "Paired devices" : "Pair a device"}
      </button>
    </div>
  {/if}
  <div class="setting">
    <span>Trip file</span>
    <button type="button" title="Open a .btt trip file as a new trip" onclick={() => tripInput?.click()}>
      Import trip…
    </button>
    <input
      bind:this={tripInput}
      type="file"
      accept=".btt,application/json"
      hidden
      onchange={(event) => void importPickedTrip(event.currentTarget)}
    />
  </div>
  <div class="setting">
    <span>Backup</span>
    <div class="buttons">
      <button type="button" onclick={() => void saveBackup()}>Save backup</button>
      <button type="button" onclick={() => backupInput?.click()}>Restore…</button>
    </div>
    <input
      bind:this={backupInput}
      type="file"
      accept=".json,application/json"
      hidden
      onchange={(event) => void restorePickedBackup(event.currentTarget)}
    />
  </div>
  <p class="hint">
    A backup is a file with all trips, traveller profiles and settings. It does not contain the
    timetable or paired devices. A restore adds what is missing and replaces no trip.
  </p>
  {#if outcome !== null}
    <p class="hint" class:failed={outcome.failed} role="status">{outcome.message}</p>
  {/if}
  <div class="setting">
    <span>About BigTrainTrip</span>
    <button type="button" onclick={onAbout}>About</button>
  </div>
</Dialog>

<style>
  .setting {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-2);
  }

  .hint {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--text-small);
  }

  .failed {
    color: var(--color-notice);
  }
</style>
