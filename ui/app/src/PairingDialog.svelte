<script lang="ts">
  // Lists the paired devices, shows the code that pairs another device with this one, or accepts
  // the code of the other device. Synchronization starts only after the user asks for the code or
  // enters one.
  import { commands, type SynchronizationStatus } from "@btt/shared/bindings";
  import { confirmPress } from "@btt/shared/confirm-press";

  import DeviceNameField from "./DeviceNameField.svelte";
  import Dialog from "./Dialog.svelte";
  import InvitationLink from "./InvitationLink.svelte";
  import { commandErrorMessage } from "./tauri-trip-source.svelte";

  let {
    status,
    deviceName = $bindable(),
    onEnterCode,
    onClose,
  }: {
    status: SynchronizationStatus;
    /** The name of this device. */
    deviceName: string;
    /** Opens a code or link. Returns the message of a failure, or `null`. */
    onEnterCode: (code: string) => Promise<string | null>;
    onClose: () => void;
  } = $props();

  let link: string | null = $state(null);
  let enteredCode = $state("");
  let message: string | null = $state(null);

  /** Saves the name of this device and returns the pairing code, or `null` after a failure. */
  async function createCode(): Promise<string | null> {
    const result = await commands.createPairingLink(deviceName);
    message = result.status === "error" ? commandErrorMessage(result.error) : null;
    return result.status === "ok" ? result.data : null;
  }

  async function showCode() {
    link = await createCode();
  }

  /** Sends the new name to the paired devices. */
  async function renameDevice() {
    if (status.synchronizes_everything) {
      await createCode();
    }
  }

  /** Unpairs a device. An earlier code then no longer works, so the dialog replaces it. */
  async function unpairDevice(deviceId: string) {
    const result = await commands.unpairDevice(deviceId);
    if (result.status === "error") {
      message = commandErrorMessage(result.error);
    } else if (link !== null) {
      await showCode();
    }
  }

  async function enterCode(event: SubmitEvent) {
    event.preventDefault();
    message = await onEnterCode(enteredCode);
  }
</script>

<Dialog
  title={status.paired_devices.length > 0 ? "Paired devices" : "Pair a device"}
  {onClose}
>
  <p>
    Changes to your trips and travellers are synchronized between paired devices. Your data is
    encrypted.
  </p>
  <DeviceNameField bind:name={deviceName} onRename={renameDevice} />

  {#if status.paired_devices.length > 0}
    <div>
      <h3 id="paired-devices">Paired with</h3>
      <ul aria-labelledby="paired-devices">
        {#each status.paired_devices as device, index (device.device_id ?? index)}
          {@const name = device.name === "" ? "Unnamed device" : device.name}
          {@const deviceId = device.device_id}
          <li>
            <span>{name}</span>
            {#if deviceId !== null}
              <button
                type="button"
                class="danger-hover"
                aria-label={`Unpair ${name}`}
                {@attach confirmPress("Press again to unpair")}
                onclick={() => unpairDevice(deviceId)}
              >
                Unpair
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    </div>
    <p class="muted">
      An unpaired device keeps a copy of your trips but receives no later changes.
    </p>
  {/if}

  {#if link === null}
    <button type="button" class="primary" onclick={showCode}>Show pairing code</button>
  {:else}
    <p class="muted" role="status">
      {#if status.is_clock_wrong}
        Could not connect. Check the date and time of this device.
      {:else if status.connected_relay_count === 0}
        Connecting…
      {:else if !status.is_uploaded}
        Preparing your trips. Keep the app open.
      {:else}
        Ready to pair.
      {/if}
    </p>
    <InvitationLink {link} label="Pairing code" />
    <p class="muted">The code gives access to all your trips. Use it only on your own devices.</p>
  {/if}

  <form onsubmit={enterCode}>
    <label for="entered-code">Or enter the code from your other device</label>
    <span class="row">
      <input id="entered-code" type="text" autocomplete="off" bind:value={enteredCode} required />
      <button type="submit">Continue</button>
    </span>
  </form>
  {#if message !== null}
    <p class="error" role="alert">{message}</p>
  {/if}

  {#snippet actions()}
    <button type="button" onclick={onClose}>Close</button>
  {/snippet}
</Dialog>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }

  h3 {
    margin: 0 0 var(--space-1);
    font-size: var(--text-small);
    font-weight: normal;
    color: var(--color-text-muted);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--color-border);
    border-radius: var(--radius);
  }

  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-3);
  }

  li span {
    min-width: 0;
    overflow-wrap: anywhere;
  }

  li + li {
    border-top: 1px solid var(--color-border);
  }

  .row {
    display: flex;
    gap: var(--space-2);
  }

  .row input {
    flex: 1;
    min-width: 0;
  }

  .muted {
    color: var(--color-text-muted);
    font-size: var(--text-small);
  }
</style>
