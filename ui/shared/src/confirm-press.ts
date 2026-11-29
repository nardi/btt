import type { Attachment } from "svelte/attachments";

/** The time in milliseconds that a button stays armed after the first press. */
const armedDuration = 3000;

/**
 * Returns an attachment that makes a button ask for a second press before its `onclick` runs.
 * The first press arms the button. An armed button has the class `confirming` and shows a tip
 * with `message` below it. A second press while the button is armed runs the handler. The button
 * disarms after three seconds, on a press elsewhere, on a scroll, or on Escape.
 *
 * The attachment adds its own click listener to the button. Svelte delegates `onclick` to the
 * root of the document, so the listener on the button runs first and can stop the first click.
 */
export function confirmPress(message = "Press again to delete"): Attachment<HTMLElement> {
  return (button) => {
    let tip: HTMLElement | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;

    function placeTip(): void {
      if (tip === null) {
        return;
      }
      const bounds = button.getBoundingClientRect();
      const margin = 8;
      const width = tip.offsetWidth;
      const centre = bounds.left + bounds.width / 2;
      const left = Math.min(Math.max(centre - width / 2, margin), window.innerWidth - width - margin);
      tip.style.left = `${left}px`;
      tip.style.top = `${bounds.bottom + 6}px`;
    }

    function disarm(): void {
      clearTimeout(timer);
      button.classList.remove("confirming");
      tip?.remove();
      tip = null;
      document.removeEventListener("pointerdown", pressElsewhere, true);
      document.removeEventListener("keydown", pressEscape, true);
      window.removeEventListener("scroll", disarm, true);
      window.removeEventListener("resize", disarm);
    }

    function pressElsewhere(event: PointerEvent): void {
      if (!button.contains(event.target as Node)) {
        disarm();
      }
    }

    function pressEscape(event: KeyboardEvent): void {
      if (event.key === "Escape") {
        disarm();
      }
    }

    function arm(): void {
      button.classList.add("confirming");
      tip = document.createElement("div");
      tip.className = "confirm-tip";
      tip.setAttribute("role", "status");
      tip.textContent = message;
      document.body.append(tip);
      placeTip();
      timer = setTimeout(disarm, armedDuration);
      document.addEventListener("pointerdown", pressElsewhere, true);
      document.addEventListener("keydown", pressEscape, true);
      window.addEventListener("scroll", disarm, true);
      window.addEventListener("resize", disarm);
    }

    function click(event: MouseEvent): void {
      if (button.classList.contains("confirming")) {
        // The second press goes through to the handler of the button.
        disarm();
        return;
      }
      event.preventDefault();
      event.stopImmediatePropagation();
      arm();
    }

    button.addEventListener("click", click);
    return () => {
      button.removeEventListener("click", click);
      disarm();
    };
  };
}
