<script lang="ts">
  // Covers the app when another tab runs the backend, because this tab cannot save changes then.
</script>

<div class="backdrop" role="alertdialog" aria-modal="true" aria-labelledby="released-title">
  <div class="dialog">
    <h2 id="released-title">BigTrainTrip is open in another tab</h2>
    <p>Your changes are saved. Only one tab can show your trips at a time.</p>
    <button type="button" class="primary" onclick={() => window.location.reload()}>Use here</button>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: grid;
    place-items: center;
    background: rgb(0 0 0 / 35%);
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    box-sizing: border-box;
    width: min(420px, calc(100vw - 2 * var(--space-4)));
    padding: var(--space-4) var(--space-6);
    border: 1px solid var(--color-border);
    border-radius: var(--radius);
    background: var(--color-surface);
  }

  h2 {
    margin: 0;
    font-weight: 700;
    font-size: var(--text-heading);
  }

  p {
    margin: 0;
  }

  button {
    align-self: flex-end;
  }
</style>
