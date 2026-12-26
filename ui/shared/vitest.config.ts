import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

export default defineConfig({
  // The plugin compiles the runes in `.svelte.ts` modules, such as the main currency.
  plugins: [svelte()],
});
