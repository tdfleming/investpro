import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import ComponentGallery from "../features/dev/ComponentGallery";
import { exposedIcons, unnamedControls } from "./a11y";

describe("a11y helpers", () => {
  it("flags icon-only buttons, unlabelled inputs and nameless focusable boxes", () => {
    const { container } = render(
      <div>
        <button type="button">
          <svg aria-hidden="true" />
        </button>
        <input type="text" />
        <div tabIndex={0} />
        <button type="button" aria-label="Close">
          <svg aria-hidden="true" />
        </button>
        <label>
          Name <input type="text" />
        </label>
      </div>,
    );
    const found = unnamedControls(container);
    expect(found).toHaveLength(3);
    expect(found[0]).toMatch(/^button:/);
    expect(found[1]).toMatch(/^textbox:/);
    expect(found[2]).toMatch(/^tabindex=0:/);
  });
});

describe("shared components (UI_SPEC §7) via the dev gallery", () => {
  it("every control has an accessible name and every icon is hidden from AT", () => {
    const { container } = render(<ComponentGallery />);
    expect(unnamedControls(container)).toEqual([]);
    expect(exposedIcons(container)).toEqual([]);
  });
});
