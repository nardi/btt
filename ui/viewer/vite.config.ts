import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vite";

// GitHub Pages serves the viewer from the root of its own domain, which is the default base path.
export default defineConfig({
  plugins: [svelte()],
  build: {
    target: "es2022",
  },
});
