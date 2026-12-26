<script lang="ts">
  // The viewer: reads the trip from the link, from a trip file, from a picture of its QR code or
  // from the camera, and shows it read-only.
  import type { TripSnapshot } from "@btt/shared/bindings";
  import Logo from "@btt/shared/components/Logo.svelte";
  import CurrencySelect from "@btt/shared/components/CurrencySelect.svelte";
  import ThemeSwitch from "@btt/shared/components/ThemeSwitch.svelte";
  import { onMount } from "svelte";

  import AboutPage from "./AboutPage.svelte";
  import LandingPage from "./LandingPage.svelte";
  import { SnapshotLinkError } from "./link/errors";
  import { parseSnapshotFile } from "./link/snapshot-file";
  import { decodeSnapshotLink } from "./link/snapshot-link";
  import { readQrCodeFromImage, tripPayloadOfQr } from "./qr/qr-reader";
  import QrScanner from "./qr/QrScanner.svelte";
  import { nameEmptyPlacesByStation } from "./place-names";
  import { snapshotHasPrices } from "./snapshot-prices";
  import TripPage from "./TripPage.svelte";

  /** What the page shows in its main area. */
  type Content =
    | { phase: "welcome" }
    | { phase: "loading" }
    | { phase: "failed"; error: SnapshotLinkError }
    | { phase: "trip"; snapshot: TripSnapshot };

  let content: Content = $state({ phase: "welcome" });
  let showAbout = $state(false);
  let showScanner = $state(false);
  let fileInput: HTMLInputElement | undefined = $state();

  /** Reads the trip from the fragment of the address, which is empty when the page has no trip. */
  async function openFragment() {
    const fragment = location.hash;
    if (fragment.length <= 1) {
      content = { phase: "welcome" };
      return;
    }
    content = { phase: "loading" };
    try {
      content = { phase: "trip", snapshot: nameEmptyPlacesByStation(await decodeSnapshotLink(fragment)) };
    } catch (error) {
      content = { phase: "failed", error: asLinkError(error) };
    }
  }

  /** Opens the trip of a payload that a QR code held, and puts it in the address. */
  async function openPayload(payload: string) {
    showScanner = false;
    showAbout = false;
    history.replaceState(null, "", `#${payload}`);
    await openFragment();
  }

  /** Reads a file the traveller picked: a trip file, or a picture of the QR code of a trip. */
  async function openFile(event: Event & { currentTarget: HTMLInputElement }) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (file === undefined) {
      return;
    }
    content = { phase: "loading" };
    try {
      if (file.type.startsWith("image/")) {
        const text = await readQrCodeFromImage(file);
        const payload = text === null ? null : tripPayloadOfQr(text);
        if (payload === null) {
          content = {
            phase: "failed",
            error: new SnapshotLinkError(
              "malformed",
              text === null ? "no QR code in the picture" : "the QR code is no trip",
            ),
          };
          return;
        }
        await openPayload(payload);
        return;
      }
      content = { phase: "trip", snapshot: nameEmptyPlacesByStation(parseSnapshotFile(await file.text())) };
      showAbout = false;
    } catch (error) {
      content = { phase: "failed", error: asLinkError(error) };
    }
  }

  /** Turns anything a reader threw into an error with a kind, so the page can explain it. */
  function asLinkError(error: unknown): SnapshotLinkError {
    return error instanceof SnapshotLinkError
      ? error
      : new SnapshotLinkError("malformed", "the trip could not be read");
  }

  /** Explains a failure in plain words, with what the traveller can do about it. */
  function failureMessage(error: SnapshotLinkError): string {
    switch (error.kind) {
      case "cut":
        return (
          "This link looks cut off. Some chat apps drop the last characters of a long link. " +
          "Ask for the link again, and copy the whole link this time."
        );
      case "newer-schema":
        return (
          "This trip was made with a newer version of BigTrainTrip than this page knows. " +
          "Reload the page to get the newest viewer."
        );
      case "too-large":
        return "This link is larger than this page reads, so it is not a trip link from BigTrainTrip.";
      default:
        return (
          "This does not hold a trip from BigTrainTrip. Check that you copied the whole link, " +
          "or that the picture shows the whole QR code."
        );
    }
  }

  /** Returns a date as a day and a month, such as "11 October". */
  function formatDay(isoDate: string): string {
    return new Intl.DateTimeFormat("en-GB", { day: "numeric", month: "long", timeZone: "UTC" }).format(
      new Date(`${isoDate}T00:00:00Z`),
    );
  }

  onMount(() => {
    void openFragment();
    const reopen = () => {
      showAbout = false;
      void openFragment();
    };
    window.addEventListener("hashchange", reopen);
    return () => window.removeEventListener("hashchange", reopen);
  });

  // The tab title names the trip, or the app on the landing page.
  $effect(() => {
    document.title =
      content.phase === "trip"
        ? `${content.snapshot.trip.name} on BigTrainTrip`
        : content.phase === "welcome"
          ? "BigTrainTrip"
          : "BigTrainTrip trip";
  });
</script>

<main class:trip-open={content.phase === "trip" && !showAbout}>
  <header>
    <div class="title">
      <Logo height={40} />
      {#if content.phase === "trip"}
        <h1 class="trip-name">{content.snapshot.trip.name}</h1>
      {/if}
    </div>
    <div class="actions">
      <!-- The landing page has these buttons in its own section about shared trips. -->
      {#if content.phase !== "welcome" || showAbout}
        <button type="button" onclick={() => (showScanner = true)}>Scan a QR code</button>
        <button type="button" onclick={() => fileInput?.click()}>Open a file</button>
      {/if}
      <button type="button" onclick={() => (showAbout = !showAbout)} aria-pressed={showAbout}>About</button>
      <CurrencySelect />
      <ThemeSwitch />
    </div>
    <input
      bind:this={fileInput}
      class="file-input"
      type="file"
      accept=".btt,application/json,image/*"
      onchange={openFile}
      tabindex="-1"
      aria-hidden="true"
    />
  </header>

  {#if showScanner}
    <QrScanner onPayload={(payload) => void openPayload(payload)} onClose={() => (showScanner = false)} />
  {/if}

  {#if showAbout}
    <AboutPage onClose={() => (showAbout = false)} />
  {:else if content.phase === "trip"}
    <p class="planned">
      Planned on {formatDay(content.snapshot.planned_at)}.{snapshotHasPrices(content.snapshot)
        ? " Prices are estimates as of that day."
        : ""}
    </p>
    <TripPage snapshot={content.snapshot} />
  {:else if content.phase === "loading"}
    <p class="message">Opening the trip…</p>
  {:else if content.phase === "failed"}
    <section class="message" role="alert">
      <p>{failureMessage(content.error)}</p>
      {#if content.error.kind === "newer-schema"}
        <button type="button" onclick={() => location.reload()}>Reload the page</button>
      {/if}
    </section>
  {:else}
    <LandingPage onScan={() => (showScanner = true)} onOpenFile={() => fileInput?.click()} />
  {/if}
</main>

<style>
  main {
    max-width: 880px;
    margin: 0 auto;
    padding: var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    box-sizing: border-box;
    min-height: 100dvh;
  }

  main.trip-open {
    max-width: none;
    height: 100dvh;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    flex-wrap: wrap;
  }

  .title {
    display: flex;
    align-items: center;
    gap: var(--space-4);
    min-width: 0;
  }

  .trip-name {
    margin: 0;
    font-size: var(--text-title);
    line-height: 1.15;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .file-input {
    display: none;
  }

  .planned {
    margin: 0;
    color: var(--color-text-muted);
    font-size: var(--text-small);
  }

  .message {
    max-width: 560px;
    margin: var(--space-6) auto;
  }

  @media (max-width: 760px) {
    .trip-name {
      font-size: var(--text-section);
    }
  }
</style>
