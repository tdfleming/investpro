// Lightweight accessibility assertions for screen tests (P7-05). No axe: Testing Library's
// role queries already compute accessible names (dom-accessibility-api), so a control whose
// computed name is "" is one a screen reader would announce as just "button" / "edit text".
import { within } from "@testing-library/react";

const NAMED_ROLES = [
  "button",
  "link",
  "textbox",
  "searchbox",
  "combobox",
  "listbox",
  "spinbutton",
  "checkbox",
  "radio",
  "switch",
  "slider",
  "tab",
  "option",
  "menuitem",
  "dialog",
  "navigation",
  "region",
] as const;

/**
 * Every visible interactive element (and dialog/landmark) in `container` that has no
 * accessible name, as short descriptions. Expect it to equal `[]`.
 */
export function unnamedControls(container: HTMLElement = document.body): string[] {
  const out: string[] = [];
  for (const role of NAMED_ROLES) {
    for (const el of within(container).queryAllByRole(role, { name: "" })) {
      out.push(`${role}: ${el.outerHTML.slice(0, 160)}`);
    }
  }
  // Anything focusable by Tab that isn't a native control needs a name too (scroll boxes,
  // clickable rows, resize handles).
  for (const el of Array.from(container.querySelectorAll<HTMLElement>('[tabindex="0"]'))) {
    const named =
      el.getAttribute("aria-label") ||
      el.getAttribute("aria-labelledby") ||
      (el.textContent ?? "").trim() !== "";
    if (!named) out.push(`tabindex=0: ${el.outerHTML.slice(0, 160)}`);
  }
  return out;
}

/** Icons inside buttons must be hidden from assistive tech (the button carries the name). */
export function exposedIcons(container: HTMLElement = document.body): string[] {
  return Array.from(container.querySelectorAll("svg"))
    .filter((svg) => svg.getAttribute("aria-hidden") !== "true" && !svg.getAttribute("role"))
    .map((svg) => svg.outerHTML.slice(0, 120));
}
