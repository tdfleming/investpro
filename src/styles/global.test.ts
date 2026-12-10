import { describe, expect, it } from "vitest";
import globalCss from "./global.css?raw";

describe("global.css accessibility rules (UI_SPEC §3, §9)", () => {
  it("draws the focus ring with --focus on every :focus-visible element", () => {
    expect(globalCss).toMatch(/:focus-visible\s*{\s*outline:\s*2px solid var\(--focus\);/);
  });

  it("turns transitions and animations off under prefers-reduced-motion", () => {
    const at = globalCss.indexOf("@media (prefers-reduced-motion: reduce)");
    expect(at).toBeGreaterThan(-1);
    const block = globalCss.slice(at, at + 400);
    expect(block).toContain("transition-duration: 0.01ms !important");
    expect(block).toContain("animation-duration: 0.01ms !important");
  });

  it("uses no raw hex colours outside the @theme white", () => {
    const hex = globalCss.match(/#[0-9a-fA-F]{3,8}\b/g) ?? [];
    expect(hex).toEqual(["#ffffff"]);
  });
});
