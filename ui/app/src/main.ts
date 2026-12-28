import "@btt/shared/styles/theme.css";
// Marks the document with the theme before the app mounts, so the first paint has its colours.
import "@btt/shared/theme.svelte";

import { mount } from "svelte";

import { setAppFeatures } from "@btt/shared/app-features";
import { preventPageZoom } from "@btt/shared/page-zoom";

import App from "./App.svelte";

const target = document.getElementById("app");
if (target === null) {
  throw new Error("index.html has no #app element");
}

setAppFeatures({ synchronization: import.meta.env.VITE_SYNCHRONIZATION !== "false" });

preventPageZoom();

export default mount(App, { target });
