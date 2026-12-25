<script lang="ts">
  // The X button that closes a dialog. It stays in the top right corner while the dialog scrolls.
  // It must be the first element in the dialog, so that the title is beside it.
  import Icon from "./Icon.svelte";

  let {
    onClose,
    disabled = false,
  }: {
    onClose: () => void;
    /** Whether the dialog cannot close at this time. */
    disabled?: boolean;
  } = $props();
</script>

<div class="corner">
  <button
    type="button"
    class="icon-button large"
    aria-label="Close"
    title="Close"
    {disabled}
    onclick={onClose}
  >
    <Icon name="close" />
  </button>
</div>

<style>
  /* The wrapper has no height, so the button does not move the content of the dialog. A dialog
     without a gap between its elements sets `--close-button-gap` to zero. */
  .corner {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    flex: none;
    justify-content: flex-end;
    align-items: flex-start;
    height: 0;
    margin-bottom: calc(-1 * var(--close-button-gap, var(--space-3)));
  }

  button {
    box-shadow: 0 1px 4px rgb(0 0 0 / 20%);
  }

  /* The title leaves space for the button. */
  .corner + :global(*) {
    min-height: 32px;
    padding-right: 40px;
    align-content: center;
  }
</style>
