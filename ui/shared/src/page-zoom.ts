// Stops the zoom of the whole page on touch screens.
//
// The viewport tag and the `touch-action` rule in `theme.css` cover most browsers. Safari on iOS
// ignores the viewport limit for a pinch, and reports the pinch as a gesture event instead.

/** Cancels the pinch gesture of Safari. Other browsers never send the event. */
export function preventPageZoom(): void {
  document.addEventListener("gesturestart", (event) => event.preventDefault(), { passive: false });
}
