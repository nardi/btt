<script lang="ts">
  // Helps the user to see the same trips in Safari and in the app on the Home Screen of an iPhone
  // or iPad. The two have separate storage.
  import { appFeatures } from "@btt/shared/app-features";
  import { commands, type SynchronizationStatus } from "@btt/shared/bindings";

  import { commandErrorMessage } from "./tauri-trip-source.svelte";

  let {
    status,
    hasTrips,
    deviceName,
    onEnterCode,
  }: {
    status: SynchronizationStatus;
    hasTrips: boolean;
    /** The name of this device. */
    deviceName: string;
    /** Opens the dialog with the field for a code. */
    onEnterCode: () => void;
  } = $props();

  const iosContext = appFeatures().iosContext;
  const isPaired = $derived(status.paired_devices.length > 0);
  let message: string | null = $state(null);

  async function connect() {
    const result = await commands.createPairingLink(deviceName);
    message = result.status === "error" ? commandErrorMessage(result.error) : null;
  }

  async function copyCode() {
    const result = await commands.createPairingLink(deviceName);
    if (result.status === "error") {
      message = commandErrorMessage(result.error);
      return;
    }
    try {
      await navigator.clipboard.writeText(result.data);
      message = "Code copied.";
    } catch {
      message = "Could not copy the code. Select Pair a device to see it.";
    }
  }
</script>

{#if iosContext === "BrowserTab" && hasTrips && !isPaired}
  <section class="notice" aria-label="App on the Home Screen">
    {#if !status.synchronizes_everything}
      <p>
        Safari deletes the trips in this tab after 7 days without a visit. An app on the Home Screen
        keeps them. Select Connect to synchronize your trips with that app. Your data is encrypted.
      </p>
      <button type="button" class="primary" onclick={connect}>Connect</button>
    {:else if !status.is_uploaded}
      <p role="status">Preparing your trips. Keep this tab open.</p>
    {:else}
      <p>
        Your trips are ready. Select the Share button of Safari, and then Add to Home Screen. The app
        shows your trips when you open it.
      </p>
      <p>Is the app on your Home Screen already? Copy the code, and enter it there.</p>
      <button type="button" onclick={copyCode}>Copy the code</button>
    {/if}
    {#if message !== null}
      <p role="status">{message}</p>
    {/if}
  </section>
{:else if iosContext === "HomeScreen" && !hasTrips}
  <section class="notice" aria-label="Trips from the browser">
    {#if isPaired}
      <p role="status">
        This app is paired with your browser, but no trips have arrived. Open BigTrainTrip in the
        browser, and keep it open until your trips appear here.
      </p>
    {:else}
      <p>
        Do you have trips in the browser? Open BigTrainTrip there, select Connect, and copy the code.
        Then enter the code here.
      </p>
      <button type="button" onclick={onEnterCode}>Enter the code</button>
    {/if}
  </section>
{/if}

<style>
  .notice {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-4);
    border: 1px solid var(--color-border);
    border-radius: var(--radius);
    background: var(--color-surface);
  }

  p {
    margin: 0;
  }
</style>
