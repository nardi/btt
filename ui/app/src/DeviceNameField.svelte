<script lang="ts">
  // The field with the name of this device, which the paired devices show.
  let {
    name = $bindable(),
    onRename = () => {},
  }: {
    name: string;
    /** Runs after the user entered another name. */
    onRename?: () => void;
  } = $props();
</script>

<label>
  Name of this device
  <input type="text" autocomplete="off" maxlength="40" bind:value={name} onchange={onRename} />
</label>

<style>
  label {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  input {
    flex: 1;
    min-width: 12em;
  }
</style>
