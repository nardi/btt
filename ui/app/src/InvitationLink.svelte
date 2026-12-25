<script lang="ts">
  // An invitation as a link that the user can copy and as a QR code.
  import QrCode from "@btt/shared/components/QrCode.svelte";
  import { qrCodeOfText } from "@btt/shared/qr";

  let { link, label }: { link: string; label: string } = $props();

  const inputId = $props.id();
  let message: string | null = $state(null);
  const qrCode = $derived(qrCodeOfText(link));

  async function copyLink() {
    try {
      await navigator.clipboard.writeText(link);
      message = "Copied.";
    } catch {
      message = "Could not copy. Select the text and copy it by hand.";
    }
  }
</script>

<div class="invitation">
  <label class="label" for={inputId}>{label}</label>
  <div class="row">
    <input
      id={inputId}
      type="text"
      readonly
      value={link}
      onfocus={(event) => event.currentTarget.select()}
    />
    <button type="button" class="primary" onclick={copyLink}>Copy</button>
  </div>
  {#if message !== null}
    <p class="message" role="status">{message}</p>
  {/if}
  {#if qrCode !== null}
    <div class="qr"><QrCode matrix={qrCode} label="QR code: {label}" /></div>
    <p class="message">You can also scan the code with a phone camera.</p>
  {/if}
</div>

<style>
  .invitation {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }

  .label,
  .message {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--text-small);
  }

  .row {
    display: flex;
    gap: var(--space-2);
  }

  .row input {
    flex: 1;
    min-width: 0;
    font-family: monospace;
    font-size: var(--text-small);
  }

  .qr {
    align-self: center;
  }
</style>
