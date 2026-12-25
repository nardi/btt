<script lang="ts">
  // Asks the user before this device pairs with the one that created the code. A link can come
  // from another person, and pairing gives that person all trips.
  import DeviceNameField from "./DeviceNameField.svelte";
  import Dialog from "./Dialog.svelte";

  let {
    deviceName = $bindable(),
    onPair,
    onClose,
  }: {
    /** The name of this device. */
    deviceName: string;
    onPair: () => void;
    onClose: () => void;
  } = $props();
</script>

<Dialog title="Pair this device?" {onClose}>
  <p>
    Both devices will show all your trips and travellers. Continue only if the code comes from your
    own device.
  </p>
  <DeviceNameField bind:name={deviceName} />
  {#snippet actions()}
    <button type="button" onclick={onClose}>Cancel</button>
    <button type="button" class="primary" onclick={onPair}>Pair</button>
  {/snippet}
</Dialog>
