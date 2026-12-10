// Keyboard helpers shared by the global shortcuts (UI_SPEC §8) and the in-window dialogs
// (UI_SPEC §9: dialogs trap focus and restore it on close).

/**
 * True when `target` is somewhere the user types: a text-like `<input>`, `<textarea>`,
 * `<select>`, a combobox or a contenteditable element. Single-letter shortcuts (B / S) must
 * not fire there (UI_SPEC §8).
 */
export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  if (target instanceof HTMLInputElement) {
    // Buttons and toggles don't take text; every other input type does (text, number,
    // date, time, search, password, …).
    return !["button", "submit", "reset", "checkbox", "radio", "range", "color", "file"].includes(
      target.type,
    );
  }
  const role = target.getAttribute("role");
  return role === "combobox" || role === "textbox" || role === "searchbox";
}

/** True when the event carries any modifier (⌘, Ctrl, Alt/Option or Shift). */
export function hasModifier(
  e: KeyboardEvent | { metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean },
): boolean {
  return e.metaKey || e.ctrlKey || e.altKey || e.shiftKey;
}

/**
 * The side-nav shortcut ⌘1…⌘N / Ctrl+1…N (UI_SPEC §8; Guided §10.3): the 0-based item index
 * for `e`, or null when `e` is not one of the first `count` (≤ 9) digit shortcuts. Alt and
 * Shift combinations are left alone.
 */
export function navShortcutIndex(
  e: { key: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean },
  count: number,
): number | null {
  if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return null;
  if (!/^[1-9]$/.test(e.key)) return null;
  const index = Number.parseInt(e.key, 10) - 1;
  return index < Math.min(count, 9) ? index : null;
}

/** True when an in-window modal dialog is open (its own keys take priority). */
export function modalOpen(doc: Document = document): boolean {
  return doc.querySelector('[role="dialog"][aria-modal="true"]') !== null;
}

const CANDIDATES = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "summary",
  "[tabindex]:not([tabindex='-1'])",
  "[contenteditable='true']",
].join(", ");

/**
 * The elements Tab can reach inside `container`, in DOM order. A radio group is one Tab
 * stop: only its checked radio (or its first radio when none is checked) is included.
 */
export function tabbables(container: HTMLElement): HTMLElement[] {
  const all = Array.from(container.querySelectorAll<HTMLElement>(CANDIDATES)).filter(
    (el) => !el.hidden && el.closest("[hidden], [inert]") === null && el.tabIndex >= 0,
  );
  const seenGroups = new Set<string>();
  return all.filter((el) => {
    if (!(el instanceof HTMLInputElement) || el.type !== "radio" || el.name === "") return true;
    const group = Array.from(
      container.querySelectorAll<HTMLInputElement>(`input[type="radio"]`),
    ).filter((r) => r.name === el.name && !r.disabled);
    const stop = group.find((r) => r.checked) ?? group[0];
    if (el !== stop || seenGroups.has(el.name)) return false;
    seenGroups.add(el.name);
    return true;
  });
}

/**
 * Keeps Tab / Shift+Tab inside `container` (call from its keydown handler). Returns true
 * when it moved focus itself.
 */
export function trapTab(
  e: { key: string; shiftKey: boolean; preventDefault: () => void },
  container: HTMLElement,
): boolean {
  if (e.key !== "Tab") return false;
  const items = tabbables(container);
  const first = items[0];
  const last = items[items.length - 1];
  if (!first || !last) {
    e.preventDefault();
    return true;
  }
  const active = document.activeElement;
  const inside = active instanceof HTMLElement && container.contains(active);
  if (e.shiftKey && (active === first || !inside)) {
    e.preventDefault();
    last.focus();
    return true;
  }
  if (!e.shiftKey && (active === last || !inside)) {
    e.preventDefault();
    first.focus();
    return true;
  }
  return false;
}
