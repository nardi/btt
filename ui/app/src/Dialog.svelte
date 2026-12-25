<script lang="ts">
  // A dialog above the page, with a title, a close button and an optional row of buttons.
  import CloseButton from "@btt/shared/components/CloseButton.svelte";
  import { backdropTransition, emerge } from "@btt/shared/motion";
  import type { Snippet } from "svelte";
  import { fade } from "svelte/transition";

  let {
    title,
    children,
    actions,
    onClose,
  }: {
    title: string;
    children: Snippet;
    /** The buttons at the bottom. */
    actions?: Snippet;
    onClose: () => void;
  } = $props();

  const titleId = $props.id();
</script>

<svelte:window
  onkeydown={(event) => {
    if (event.key === "Escape") {
      onClose();
    }
  }}
/>

<div class="backdrop" role="presentation" transition:fade={backdropTransition()}>
  <div class="dialog" transition:emerge role="dialog" aria-modal="true" aria-labelledby={titleId}>
    <CloseButton {onClose} />
    <h2 id={titleId}>{title}</h2>
    {@render children()}
    {#if actions !== undefined}
      <div class="actions">{@render actions()}</div>
    {/if}
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 10;
    display: grid;
    place-items: center;
    overflow-y: auto;
    background: rgb(0 0 0 / 35%);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    box-sizing: border-box;
    width: min(520px, calc(100vw - 2 * var(--space-4)));
    max-height: calc(100dvh - 2 * var(--space-4));
    overflow-y: auto;
    padding: var(--space-4) var(--space-6);
    border: 1px solid var(--color-border);
    border-radius: var(--radius);
    background: var(--color-surface);
  }

  .dialog :global(p) {
    margin: 0;
  }

  h2 {
    margin: 0;
    font-weight: 700;
    font-size: var(--text-heading);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-2);
  }
</style>
