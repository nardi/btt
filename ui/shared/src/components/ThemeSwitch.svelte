<script lang="ts">
  // A button that steps through the themes: follow the system, light and dark.
  import Icon, { type IconName } from "./Icon.svelte";
  import { setThemeChoice, theme, type ThemeChoice } from "../theme.svelte";

  let {
    written = false,
  }: {
    /** Whether the button shows the name of the pick next to the icon. */
    written?: boolean;
  } = $props();

  /** The order the button steps through, with the icon, the label and the name of each pick. */
  const choices: readonly { choice: ThemeChoice; icon: IconName; label: string; name: string }[] = [
    { choice: "system", icon: "contrast", label: "Theme follows the system", name: "Follow system" },
    { choice: "light", icon: "sun", label: "Light theme", name: "Light" },
    { choice: "dark", icon: "moon", label: "Dark theme", name: "Dark" },
  ];

  const position = $derived(Math.max(0, choices.findIndex((entry) => entry.choice === theme.choice)));
  const current = $derived(choices[position]!);
  const next = $derived(choices[(position + 1) % choices.length]!);
</script>

<button
  type="button"
  class={written ? "with-icon" : "icon-button large"}
  aria-label={`${written ? current.name : current.label}. Switch to: ${next.label.toLowerCase()}`}
  title={`${current.label}. Click for: ${next.label.toLowerCase()}`}
  onclick={() => setThemeChoice(next.choice)}
>
  <Icon name={current.icon} />
  {#if written}
    {current.name}
  {/if}
</button>
