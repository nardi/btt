<script lang="ts">
  // The part of the share dialog that connects other people to the trip.
  import { confirmPress } from "@btt/shared/confirm-press";
  import {
    commands,
    type CommandError,
    type ShareRight,
    type SynchronizationStatus,
    type TripId,
  } from "@btt/shared/bindings";
  import { untrack } from "svelte";

  import InvitationLink from "./InvitationLink.svelte";
  import { findTripSynchronization } from "./synchronization";
  import { commandErrorMessage } from "./tauri-trip-source.svelte";

  let {
    tripId,
    status,
    suggestedName,
  }: {
    tripId: TripId;
    status: SynchronizationStatus;
    /** The name in the name field before the user has chosen one. */
    suggestedName: string;
  } = $props();

  const connection = $derived(findTripSynchronization(status, tripId));
  const canEdit = $derived(connection === null || connection.editability === "Editable");
  const isSharedByUser = $derived(connection?.sharing === "SharedByUser");

  let editorName = $state(untrack(() => status.editor_name || suggestedName));
  let link: { right: ShareRight; address: string } | null = $state(null);
  let message: string | null = $state(null);

  /** Shows the error of a command, or removes the message of an earlier one. */
  function showResult(result: { status: "ok" } | { status: "error"; error: CommandError }) {
    message = result.status === "error" ? commandErrorMessage(result.error) : null;
  }

  async function saveName() {
    showResult(await commands.setEditorName(editorName.trim()));
  }

  async function createLink(right: ShareRight) {
    await saveName();
    const result = await commands.createTripLink(tripId, right);
    showResult(result);
    if (result.status === "ok") {
      link = { right, address: result.data };
    }
  }

  async function stopSharing() {
    showResult(await commands.stopSharingTrip(tripId));
    link = null;
  }

  async function deleteForEveryone() {
    showResult(await commands.deleteTripForEveryone(tripId));
  }
</script>

<section>
  <h3>Share and stay connected</h3>
  <p>
    The receiver sees each later change. The trip is encrypted. Traveller names and ages are not
    included.
  </p>
  <label class="name">
    Your name
    <input type="text" bind:value={editorName} onchange={saveName} autocomplete="name" />
  </label>
  <div class="buttons">
    {#if canEdit}
      <button type="button" onclick={() => createLink("Edit")}>Link for editing</button>
    {/if}
    <button type="button" onclick={() => createLink("View")}>Link for viewing</button>
  </div>
  {#if link !== null}
    <p>
      {#if link.right === "Edit"}
        Anyone with this link can edit the trip and share it with others.
      {:else}
        Anyone with this link can see the trip and its later changes.
      {/if}
    </p>
    {#key link.address}
      <InvitationLink
        link={link.address}
        label={link.right === "Edit" ? "Link for editing" : "Link for viewing"}
      />
    {/key}
    {#if status.is_clock_wrong}
      <p role="status">Could not connect. Check the date and time of this device.</p>
    {:else if !status.is_uploaded}
      <p class="muted" role="status">Preparing the link. Keep the app open.</p>
    {:else}
      <p class="muted" role="status">The link is ready.</p>
    {/if}
  {/if}
  {#if isSharedByUser}
    <div class="buttons">
      <button
        type="button"
        class="danger-hover"
        {@attach confirmPress("Press again to stop. Other people lose the trip.")}
        onclick={stopSharing}
      >
        Stop sharing
      </button>
      <button
        type="button"
        class="danger-hover"
        {@attach confirmPress("Press again to delete the trip for all people")}
        onclick={deleteForEveryone}
      >
        Delete for everyone
      </button>
    </div>
  {/if}
  {#if message !== null}
    <p class="error" role="alert">{message}</p>
  {/if}
</section>

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding-bottom: var(--space-4);
    border-bottom: 1px solid var(--color-border);
  }

  h3,
  p {
    margin: 0;
  }

  .name,
  .buttons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .muted {
    color: var(--color-text-muted);
    font-size: var(--text-small);
  }
</style>
