import { afterEach, describe, expect, it } from "vitest";
import { hasModifier, isTypingTarget, modalOpen, tabbables, trapTab } from "./keyboard";

function html(markup: string): HTMLDivElement {
  const div = document.createElement("div");
  div.innerHTML = markup;
  document.body.appendChild(div);
  return div;
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("isTypingTarget", () => {
  it("is true for text-like inputs, textarea, select, combobox and contenteditable", () => {
    const root = html(`
      <input id="t" type="text"><input id="n" type="number"><input id="d" type="date">
      <textarea id="ta"></textarea><select id="s"><option>a</option></select>
      <div id="cb" role="combobox" tabindex="0"></div><div id="ce" contenteditable="true"></div>
    `);
    for (const id of ["t", "n", "d", "ta", "s", "cb"]) {
      expect(isTypingTarget(root.querySelector(`#${id}`)), id).toBe(true);
    }
    // jsdom has no isContentEditable; the attribute check covers real webviews.
    const ce = root.querySelector<HTMLElement>("#ce");
    if (ce && ce.isContentEditable !== undefined) expect(isTypingTarget(ce)).toBe(true);
  });

  it("is false for buttons, checkboxes, radios, links and the body", () => {
    const root = html(`
      <button id="b">x</button><input id="c" type="checkbox"><input id="r" type="radio">
      <a id="a" href="#">x</a>
    `);
    for (const id of ["b", "c", "r", "a"]) {
      expect(isTypingTarget(root.querySelector(`#${id}`)), id).toBe(false);
    }
    expect(isTypingTarget(document.body)).toBe(false);
    expect(isTypingTarget(null)).toBe(false);
  });
});

describe("hasModifier / modalOpen", () => {
  it("detects modifiers", () => {
    const none = { metaKey: false, ctrlKey: false, altKey: false, shiftKey: false };
    expect(hasModifier(none)).toBe(false);
    expect(hasModifier({ ...none, shiftKey: true })).toBe(true);
    expect(hasModifier({ ...none, metaKey: true })).toBe(true);
  });

  it("detects an open modal dialog", () => {
    expect(modalOpen()).toBe(false);
    html(`<div role="dialog" aria-modal="true"></div>`);
    expect(modalOpen()).toBe(true);
  });
});

describe("tabbables / trapTab", () => {
  it("lists Tab stops in order, one per radio group, skipping disabled and hidden", () => {
    const root = html(`
      <input type="radio" name="g" value="1" id="r1">
      <input type="radio" name="g" value="2" id="r2" checked>
      <input type="radio" name="g" value="3" id="r3">
      <button id="dis" disabled>x</button>
      <div hidden><button id="hid">x</button></div>
      <span tabindex="-1" id="neg">x</span>
      <input id="q"><button id="ok">OK</button>
    `);
    expect(tabbables(root).map((e) => e.id)).toEqual(["r2", "q", "ok"]);
  });

  it("wraps focus at both ends and pulls stray focus back in", () => {
    const root = html(`<button id="a">a</button><button id="b">b</button>`);
    const outside = html(`<button id="o">o</button>`).querySelector<HTMLElement>("#o");
    const a = root.querySelector<HTMLElement>("#a");
    const b = root.querySelector<HTMLElement>("#b");
    let prevented = 0;
    const ev = (shiftKey: boolean) => ({
      key: "Tab",
      shiftKey,
      preventDefault: () => {
        prevented += 1;
      },
    });

    b?.focus();
    expect(trapTab(ev(false), root)).toBe(true);
    expect(a).toHaveFocus();

    expect(trapTab(ev(true), root)).toBe(true);
    expect(b).toHaveFocus();

    a?.focus();
    expect(trapTab(ev(false), root)).toBe(false); // a → b is the browser's normal move

    outside?.focus();
    expect(trapTab(ev(false), root)).toBe(true);
    expect(a).toHaveFocus();
    expect(prevented).toBe(3);

    expect(trapTab({ key: "Enter", shiftKey: false, preventDefault: () => {} }, root)).toBe(false);
  });
});
