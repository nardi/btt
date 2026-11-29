// The transitions of the interface. Rows stack onto a list, screens slide next to each other, and
// popups and dialogs grow out of the button that opened them.

import { expoOut, quartOut } from "svelte/easing";
import { slide, type FadeParams, type TransitionConfig } from "svelte/transition";

/** Whether the traveller asked the system to keep motion to a minimum. */
export const prefersReducedMotion =
  typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The longest delay of a row of a freshly opened trip, so the stagger stays short. */
const longestStagger = 400;

/** Returns the delay of the row at a position, 50 ms per row up to the longest delay. */
export function staggerDelay(position: number): number {
  return Math.min(Math.max(position, 0) * 50, longestStagger);
}

/**
 * Returns the style of a `slide` transition at a progress, without its opacity. The style ends
 * with a semicolon, so that more properties can follow it.
 */
function heightStyle(growth: TransitionConfig | null, progress: number, remainder: number): string {
  const style = growth?.css?.(progress, remainder).replace(/opacity:[^;]*;/, "") ?? "";
  return style === "" || style.endsWith(";") ? style : `${style};`;
}

/** A transition with no duration, which the traveller gets when reduced motion is on. */
const noMotion: TransitionConfig = { duration: 0 };

/** The delay of a row that enters a list, and whether it grows to its height. See `stackIn`. */
export interface StackEntrance {
  delay?: number;
  grow?: boolean;
}

/**
 * How a row enters a list. The row drops down from above into its place, so rows that enter one
 * after the other seem to stack onto the ones before them. With `grow`, the row also grows to
 * its height, so the rows under it move down smoothly. Use `grow` for a single new row, because
 * the height change costs a layout on each frame.
 */
export function stackIn(node: Element, params: StackEntrance = {}): TransitionConfig {
  if (prefersReducedMotion) {
    return noMotion;
  }
  const duration = 480;
  const delay = params.delay ?? 0;
  const growth = params.grow ? slide(node, { duration, delay, easing: expoOut }) : null;
  return {
    duration,
    delay,
    easing: expoOut,
    css: (progress, remainder) =>
      `${heightStyle(growth, progress, remainder)}` +
      `transform: translateY(${-remainder * 28}px); opacity: ${Math.min(1, progress * 3)};`,
  };
}

/** How a row leaves a list. It shrinks to no height and moves up, so the rows under it close up. */
export function stackOut(node: Element): TransitionConfig {
  if (prefersReducedMotion) {
    return noMotion;
  }
  const growth = slide(node, { duration: 300, easing: expoOut });
  return {
    ...growth,
    css: (progress, remainder) =>
      `${heightStyle(growth, progress, remainder)}` +
      `transform: translateY(${-remainder * 16}px); opacity: ${progress};`,
  };
}

/** How the content of a part that unfolds appears while the part grows. See `unfold`. */
export interface UnfoldParams {
  /**
   * The fraction of the full height at which the content starts to appear, from 0 to 1. Use a
   * high value for a field with a focus ring, so that the clipped ring does not show.
   */
  contentFrom?: number;
  /** The delay before the part starts to unfold, in milliseconds. */
  delay?: number;
}

/**
 * How a part of a card opens and closes, such as the details of a journey. The part grows to
 * its height, and its content fades in after the part has `contentFrom` of its height. When it
 * closes, the content fades out first. If one part closes while another part opens in its
 * place, the card changes its height smoothly, because both parts use the same timing.
 *
 * A part in a row of a flex container, such as the train chips next to a date, grows to its
 * width instead, so the items after it move smoothly. While the part unfolds, it has the class
 * `unfolding`, and the focus ring of a field in it is hidden, because the part clips the ring.
 */
export function unfold(node: Element, params: UnfoldParams = {}): TransitionConfig {
  if (prefersReducedMotion) {
    return noMotion;
  }
  const duration = 560;
  const delay = params.delay ?? 0;
  const contentFrom = params.contentFrom ?? 0.3;
  const row = flexRowContainer(node);
  const growth = slide(node, { duration, delay, easing: quartOut, axis: row === null ? "y" : "x" });
  // A part that grows in width keeps its content on one line, so it does not get taller. Its
  // end margin also cancels the gap of the row, so the items after it do not jump by the gap.
  const gap = row === null ? 0 : parseFloat(getComputedStyle(row).columnGap) || 0;
  const endMargin = row === null ? 0 : parseFloat(getComputedStyle(node).marginRight) || 0;
  return {
    duration,
    delay,
    easing: quartOut,
    css: (progress, remainder) => {
      const rowStyle =
        row === null
          ? ""
          : `flex-wrap: nowrap; white-space: nowrap; ` +
            `margin-right: ${progress * endMargin - remainder * gap}px;`;
      return (
        `${heightStyle(growth, progress, remainder)}${rowStyle}` +
        `opacity: ${contentOpacity(progress, contentFrom)};`
      );
    },
    tick: (progress) => node.classList.toggle("unfolding", progress < 1),
  };
}

/**
 * Returns the flex container of an element if the element is an item in a row of that
 * container, or `null` otherwise. A parent with `display: contents` has no box, so the check
 * uses the first ancestor that has one.
 */
function flexRowContainer(node: Element): Element | null {
  let parent = node.parentElement;
  while (parent !== null && getComputedStyle(parent).display === "contents") {
    parent = parent.parentElement;
  }
  if (parent === null) {
    return null;
  }
  const style = getComputedStyle(parent);
  const isRow = style.display.endsWith("flex") && style.flexDirection.startsWith("row");
  return isRow ? parent : null;
}

/** Returns the opacity of the content of a part at a progress, see `unfold`. */
export function contentOpacity(progress: number, contentFrom: number): number {
  return Math.min(1, Math.max(0, (progress - contentFrom) / (1 - contentFrom)));
}

/**
 * How an item of a list that unfolds enters, such as a ride in the details of a journey. The
 * item moves down a short distance and fades in, after the delay in milliseconds.
 */
export function riseIn(node: Element, delay = 0): TransitionConfig {
  if (prefersReducedMotion) {
    return noMotion;
  }
  return {
    duration: 420,
    delay,
    easing: expoOut,
    css: (progress, remainder) =>
      `transform: translateY(${-remainder * 10}px); opacity: ${progress};`,
  };
}

/** Returns how the dimmed backdrop of a dialog appears and disappears. */
export function backdropTransition(): FadeParams {
  return prefersReducedMotion ? { duration: 0 } : { duration: 300 };
}

/** The order of the screens, which decides the side that a screen slides in from. */
export type ScreenOrder = readonly string[];

/**
 * Returns 1 when the screen at `to` is after the screen at `from` in the order, and -1 when it
 * is before. A screen that is not in the order counts as the first one.
 */
export function slideDirection(order: ScreenOrder, from: string, to: string): 1 | -1 {
  return Math.max(order.indexOf(to), 0) >= Math.max(order.indexOf(from), 0) ? 1 : -1;
}

/**
 * How a screen slides in or out. The screen that enters comes from the side of the direction,
 * and the screen that leaves goes to the opposite side. The two screens share one grid cell, so
 * they move side by side, like the pages of a carousel.
 */
export function slideScreen(
  _node: Element,
  params: { direction: 1 | -1 },
  options: { direction: "in" | "out" | "both" },
): TransitionConfig {
  if (prefersReducedMotion) {
    return noMotion;
  }
  const sign = options.direction === "out" ? -params.direction : params.direction;
  return {
    duration: 480,
    easing: expoOut,
    css: (_progress, remainder) => `transform: translateX(${sign * remainder * 100}%);`,
  };
}

/** A box in pixels, such as the result of `getBoundingClientRect`. */
export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * The scale and the offset that put a box exactly over a trigger, with `transform-origin` at the
 * top left corner of the box. The offset is in pixels and the scale is a fraction per axis.
 */
export interface Placement {
  x: number;
  y: number;
  scaleX: number;
  scaleY: number;
}

/** Returns the placement that shrinks the box onto the trigger. */
export function placementOnto(box: Box, trigger: Box): Placement {
  return {
    x: trigger.left - box.left,
    y: trigger.top - box.top,
    scaleX: box.width > 0 ? trigger.width / box.width : 1,
    scaleY: box.height > 0 ? trigger.height / box.height : 1,
  };
}

/**
 * Returns the CSS of a box that grows out of a trigger, at a progress from 0 (on the trigger)
 * to 1 (in its own place). The corners go from the round ends of a button to the radius of the
 * box, and the custom property `--emerge-content-opacity` fades the content in after the box
 * has most of its size. The class `emerges` in `theme.css` applies that property. The box
 * itself becomes opaque in the first part of the motion.
 */
export function emergeStyle(
  start: Placement,
  radius: number,
  startRadius: number,
  progress: number,
): string {
  const remainder = 1 - progress;
  const scaleX = start.scaleX + (1 - start.scaleX) * progress;
  const scaleY = start.scaleY + (1 - start.scaleY) * progress;
  // The corner radius is in the coordinates of the unscaled box, so each axis divides by its scale.
  const corner = startRadius + (radius - startRadius) * progress;
  const content = Math.min(1, Math.max(0, (progress - 0.5) / 0.4));
  return (
    `transform-origin: 0 0; ` +
    `transform: translate(${remainder * start.x}px, ${remainder * start.y}px) ` +
    `scale(${scaleX}, ${scaleY}); ` +
    `border-radius: ${corner / scaleX}px / ${corner / scaleY}px; ` +
    `--emerge-content-opacity: ${content}; ` +
    `opacity: ${Math.min(1, progress * 6)}`
  );
}

/** How long a click counts as the one that opened a popup or a dialog. */
const triggerLifetime = 1000;

/** The control that the traveller used last, and the time of the click. */
let lastTrigger: { element: Element; time: number } | null = null;

if (typeof document !== "undefined") {
  // The capture phase records the control before its own handler opens a popup or a dialog.
  document.addEventListener(
    "click",
    (event) => {
      const control =
        event.target instanceof Element
          ? event.target.closest("button, a, summary, [role='button']")
          : null;
      lastTrigger = control === null ? null : { element: control, time: performance.now() };
    },
    true,
  );
}

/** The control that opened each open dialog, so the dialog shrinks back into the same control. */
const triggers = new WeakMap<Element, Element>();

/** Returns a box at the centre of another box, with a fraction of its width and height. */
export function centreOf(box: Box, fraction: number): Box {
  const width = box.width * fraction;
  const height = box.height * fraction;
  return {
    left: box.left + (box.width - width) / 2,
    top: box.top + (box.height - height) / 2,
    width,
    height,
  };
}

/** Returns the box of a control and the radius of its corners. */
function triggerShape(trigger: Element): { box: Box; radius: number } {
  const box = trigger.getBoundingClientRect();
  const radius = parseFloat(getComputedStyle(trigger).borderTopLeftRadius) || 0;
  return { box, radius: Math.min(radius, box.height / 2, box.width / 2) };
}

/**
 * How a dialog grows out of the control that opened it and shrinks back into it. The dialog
 * starts with the size and the place of the control, and its content fades in when the dialog
 * has most of its size. A dialog that has no recent click, such as one that opens when the app
 * starts, grows from a small box at its own centre.
 */
export function emerge(
  node: Element,
  _params: object,
  options: { direction: "in" | "out" | "both" },
): TransitionConfig {
  if (prefersReducedMotion) {
    return noMotion;
  }
  node.classList.add("emerges");
  if (options.direction === "in" || options.direction === "both") {
    const trigger = lastTrigger;
    const recent =
      trigger !== null &&
      trigger.element.isConnected &&
      performance.now() - trigger.time < triggerLifetime;
    if (recent) {
      triggers.set(node, trigger.element);
    } else {
      triggers.delete(node);
    }
  }
  const box = node.getBoundingClientRect();
  const radius = parseFloat(getComputedStyle(node).borderTopLeftRadius) || 0;
  const trigger = triggers.get(node);
  const shape =
    trigger !== undefined && trigger.isConnected
      ? triggerShape(trigger)
      : { box: centreOf(box, 0.2), radius };
  const start = placementOnto(box, shape.box);
  return {
    duration: options.direction === "out" ? 320 : 520,
    easing: expoOut,
    css: (progress) => emergeStyle(start, radius, shape.radius, progress),
  };
}

/** Returns a CSS declaration list such as `a: 1; b: 2` as a keyframe for `Element.animate`. */
function keyframeOf(style: string): Keyframe {
  const keyframe: Keyframe = {};
  for (const declaration of style.split(";")) {
    const colon = declaration.indexOf(":");
    if (colon < 0) {
      continue;
    }
    const property = declaration.slice(0, colon).trim();
    // `Element.animate` takes CSS properties in camel case, but custom properties as written.
    const name = property.startsWith("--")
      ? property
      : property.replace(/-([a-z])/g, (_match, letter: string) => letter.toUpperCase());
    keyframe[name] = declaration.slice(colon + 1).trim();
  }
  return keyframe;
}

/**
 * Plays the growth of a popup out of its trigger, or the shrink back into it, with the same
 * motion as `emerge`. Use this for an element that the browser shows and hides itself, such as
 * a `popover`, where a Svelte transition does not run. Returns `null` when reduced motion is on.
 */
export function playEmerge(
  node: HTMLElement,
  trigger: Element,
  direction: "in" | "out",
): Animation | null {
  if (prefersReducedMotion) {
    return null;
  }
  node.classList.add("emerges");
  const box = node.getBoundingClientRect();
  const radius = parseFloat(getComputedStyle(node).borderTopLeftRadius) || 0;
  const shape = triggerShape(trigger);
  const start = placementOnto(box, shape.box);
  const steps = 30;
  const keyframes: Keyframe[] = [];
  for (let step = 0; step <= steps; step++) {
    const eased = expoOut(step / steps);
    const progress = direction === "in" ? eased : 1 - eased;
    keyframes.push(keyframeOf(emergeStyle(start, radius, shape.radius, progress)));
  }
  return node.animate(keyframes, { duration: direction === "in" ? 520 : 320, fill: "forwards" });
}
