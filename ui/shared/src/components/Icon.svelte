<script lang="ts" module>
  // The icons of the interface, drawn as outlines on a 24 by 24 grid.
  import type { MobilityMode } from "../bindings";

  /** The name of an icon. */
  export type IconName =
    | "chevron"
    | "trash"
    | "pin"
    | "moon"
    | "sun"
    | "contrast"
    | "grip"
    | "undo"
    | "redo"
    | "plus"
    | "retry"
    | "back"
    | "close"
    | "warning"
    | "info"
    | "map"
    | "list"
    | "coaches"
    | "flag"
    | "foot"
    | "bike"
    | "folding-bike"
    | "wheelchair";

  /** The icon of each mobility mode. */
  export const mobilityModeIcons: Record<MobilityMode, IconName> = {
    Foot: "foot",
    Bike: "bike",
    FoldingBike: "folding-bike",
    Wheelchair: "wheelchair",
  };

  /** The drawing of one icon. */
  interface IconShape {
    /** The path data of the strokes. */
    paths: readonly string[];
    /** The circles of the drawing, which a path cannot hold. */
    circles?: readonly { cx: number; cy: number; r: number }[];
    /** Whether the icon is filled with the text color and not drawn as an outline. */
    filled?: boolean;
  }

  const shapes: Record<IconName, IconShape> = {
    chevron: { paths: ["M6 9l6 6 6-6"] },
    flag: { paths: ["M5 21V4", "M5 4c4-2 7 2 11 0v9c-4 2-7-2-11 0"] },
    trash: {
      paths: ["M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12M9 7V4h6v3"],
    },
    pin: {
      paths: ["M12 21s-6-5.5-6-11a6 6 0 1 1 12 0c0 5.5-6 11-6 11z"],
      circles: [{ cx: 12, cy: 10, r: 2.2 }],
    },
    moon: { paths: ["M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5z"], filled: true },
    sun: {
      paths: ["M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"],
      circles: [{ cx: 12, cy: 12, r: 4 }],
    },
    contrast: { paths: ["M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z", "M12 3v18"] },
    grip: {
      paths: [],
      circles: [
        { cx: 9, cy: 6, r: 1.6 },
        { cx: 15, cy: 6, r: 1.6 },
        { cx: 9, cy: 12, r: 1.6 },
        { cx: 15, cy: 12, r: 1.6 },
        { cx: 9, cy: 18, r: 1.6 },
        { cx: 15, cy: 18, r: 1.6 },
      ],
      filled: true,
    },
    undo: { paths: ["M4 9h10a5 5 0 0 1 0 10H8M4 9l4-4M4 9l4 4"] },
    redo: { paths: ["M20 9H10a5 5 0 0 0 0 10h6M20 9l-4-4M20 9l-4 4"] },
    plus: { paths: ["M12 5v14M5 12h14"] },
    retry: { paths: ["M20 12a8 8 0 1 1-2.34-5.66M20 4v5h-5"] },
    back: { paths: ["M19 12H5M11 6l-6 6 6 6"] },
    close: { paths: ["M6 6l12 12M18 6L6 18"] },
    warning: { paths: ["M12 3.5l9.5 16.5h-19z", "M12 10v4.5M12 17.2v.3"] },
    info: {
      paths: ["M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z", "M12 11v5.5M12 7.8v.2"],
    },
    map: { paths: ["M9 4L3 6.5v13.5l6-2.5 6 2.5 6-2.5V4l-6 2.5z", "M9 4v13.5M15 6.5V20"] },
    list: { paths: ["M9 6h11M9 12h11M9 18h11M4 6h.01M4 12h.01M4 18h.01"] },
    coaches: { paths: ["M2.5 7h8.5v9H2.5z", "M13 7h8.5v9H13z", "M11 11.5h2"] },
    foot: {
      paths: ["M12 7v7M12 14l-3 7M12 14l3 7M8 11l4-3 4 3"],
      circles: [{ cx: 12, cy: 4, r: 1.8 }],
    },
    bike: {
      paths: ["M6 16l4-7h5l3 7M10 9l2 7h-6M14 6h2"],
      circles: [
        { cx: 6, cy: 16, r: 3.5 },
        { cx: 18, cy: 16, r: 3.5 },
      ],
    },
    "folding-bike": {
      paths: ["M7 17l5-8 5 8M12 9V5h3"],
      circles: [
        { cx: 7, cy: 17, r: 2.5 },
        { cx: 17, cy: 17, r: 2.5 },
      ],
    },
    wheelchair: {
      paths: ["M9 7v6h6l2 5h2", "M9 10h5"],
      circles: [
        { cx: 10, cy: 17, r: 4 },
        { cx: 9, cy: 4, r: 1.5 },
      ],
    },
  };
</script>

<script lang="ts">
  let {
    name,
    size = 16,
    turned = false,
  }: {
    name: IconName;
    /** The width and height in pixels. */
    size?: number;
    /** Whether the icon is turned over, such as a chevron of an open card. */
    turned?: boolean;
  } = $props();

  const shape = $derived(shapes[name]);
</script>

<svg
  class="icon"
  class:filled={shape.filled === true}
  class:turned
  width={size}
  height={size}
  viewBox="0 0 24 24"
  aria-hidden="true"
  focusable="false"
>
  {#each shape.paths as path (path)}
    <path d={path} />
  {/each}
  {#each shape.circles ?? [] as circle (`${circle.cx},${circle.cy}`)}
    <circle cx={circle.cx} cy={circle.cy} r={circle.r} />
  {/each}
</svg>

<style>
  .icon {
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
    transition: transform 300ms var(--ease-slide);
  }

  .icon.filled {
    fill: currentColor;
    stroke: none;
  }

  .icon.turned {
    transform: rotate(180deg);
  }
</style>
