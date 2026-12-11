import { describe, expect, it } from "vitest";
import tokensCss from "./tokens.css?raw";

/*
 * P7-05 contrast check. Parses tokens.css and checks every foreground/background pairing the
 * components actually use against WCAG 2.x AA:
 *   - "text":  4.5:1 (normal text; nearly all app text is 11–14 px)
 *   - "large": 3:1   (≥ 18.66 px bold / 24 px regular)
 *   - "ui":    3:1   (non-text: focus ring, meaningful icons, status dots, component edges)
 * The relative-luminance maths is implemented here (no dependency). The app is dark only in
 * v1 (UI_SPEC §1), so there is a single theme block (`:root`). If a light theme is added, add
 * its selector to THEMES and every pairing is checked in it too.
 */

type Level = "text" | "large" | "ui";
const MIN: Record<Level, number> = { text: 4.5, large: 3, ui: 3 };

type Pair = { fg: string; bg: string; level: Level; where: string };

/** Parse `--name: #rrggbb` and `--name: var(--other)` declarations inside one selector block. */
function parseTokens(css: string, selector = ":root"): Record<string, string> {
  const start = css.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`no ${selector} block in tokens.css`);
  const block = css.slice(start, css.indexOf("\n}", start));
  const raw: Record<string, string> = {};
  for (const m of block.matchAll(/--([\w-]+):\s*([^;]+);/g)) {
    raw[m[1]] = m[2].trim();
  }
  const out: Record<string, string> = {};
  const resolve = (name: string, depth = 0): string | undefined => {
    const v = raw[name];
    if (v === undefined || depth > 8) return undefined;
    const ref = /^var\(--([\w-]+)\)$/.exec(v);
    if (ref) return resolve(ref[1], depth + 1);
    return /^#[0-9a-fA-F]{6}$/.test(v) ? v.toLowerCase() : undefined;
  };
  for (const k of Object.keys(raw)) {
    const v = resolve(k);
    if (v) out[k] = v;
  }
  // Tailwind `text-white` / `bg-white` (global.css @theme) is the only non-token colour.
  out.white = "#ffffff";
  return out;
}

function channel(c: number): number {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const n = Number.parseInt(hex.slice(1), 16);
  const r = (n >> 16) & 255;
  const g = (n >> 8) & 255;
  const b = n & 255;
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

function contrast(a: string, b: string): number {
  const la = luminance(a);
  const lb = luminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

const SURFACES = ["bg", "bg-side", "s1", "s2", "s3", "row-alt"] as const;

const PAIRS: Pair[] = [
  // Body, secondary and muted text on every surface (cards, rails, rows, hover, selected).
  ...["text", "text-2", "muted"].flatMap((fg) =>
    SURFACES.map((bg) => ({ fg, bg, level: "text" as const, where: "page text on surfaces" })),
  ),
  // Accent text (links, active tab, info text) on surfaces.
  ...SURFACES.map((bg) => ({ fg: "accent-text", bg, level: "text" as const, where: "links" })),
  // Signal text in tables / tiles / forms (zebra rows, cards, page).
  ...["gain", "loss", "loss-text", "live"].flatMap((fg) =>
    ["bg", "s1", "s2", "row-alt", "bg-side"].map((bg) => ({
      fg,
      bg,
      level: "text" as const,
      where: "signal text (Change, side, errors, short qty, stale)",
    })),
  ),
  // Tinted boxes: Badge, Callout, Banner, ErrorState, Segmented (Buy/Sell), highlighted rows.
  { fg: "accent-text", bg: "accent-soft", level: "text", where: "Badge info, Banner info" },
  { fg: "text-2", bg: "accent-soft", level: "text", where: "Callout info body" },
  { fg: "text", bg: "accent-soft", level: "text", where: "Callout info title" },
  { fg: "gain", bg: "gain-soft", level: "text", where: "Badge gain, Segmented Buy" },
  { fg: "loss-text", bg: "loss-soft", level: "text", where: "Badge loss, Callout/Banner loss" },
  { fg: "muted", bg: "loss-soft", level: "text", where: "ErrorState / Connect request ID label" },
  { fg: "text-2", bg: "loss-soft", level: "text", where: "ErrorState request ID" },
  { fg: "text", bg: "loss-soft", level: "text", where: "secondary Button inside ErrorState" },
  { fg: "muted", bg: "accent-soft", level: "text", where: "info Callout meta" },
  { fg: "live", bg: "live-soft", level: "text", where: "Badge live, Callout live title, LIVE ON" },
  { fg: "live-text", bg: "live-soft", level: "text", where: "Callout/Banner live body" },
  { fg: "text", bg: "live-soft", level: "text", where: "fired alert row" },
  { fg: "text-2", bg: "live-soft", level: "text", where: "fired alert row secondary" },
  { fg: "muted", bg: "live-soft", level: "text", where: "fired alert row meta" },
  // Omni dock.
  { fg: "text", bg: "omni-bubble", level: "text", where: "Omni user bubble" },
  { fg: "text", bg: "omni-card", level: "text", where: "Omni action card" },
  { fg: "text-2", bg: "omni-card", level: "text", where: "Omni action card secondary" },
  { fg: "muted", bg: "omni-card", level: "text", where: "Omni action card meta" },
  // Solid buttons (13–14 px medium: normal text).
  { fg: "white", bg: "accent", level: "text", where: "primary Button" },
  { fg: "white", bg: "danger", level: "text", where: "Cancel all Button" },
  // Non-text: focus ring (outline-offset 2px, so it sits on the surrounding surface).
  ...[...SURFACES, "accent-soft", "omni-card", "live-soft", "loss-soft"].map((bg) => ({
    fg: "focus",
    bg,
    level: "ui" as const,
    where: "focus ring",
  })),
  // Non-text: meaningful status dots/icons (market status, connection, Callout icons).
  ...["gain", "live", "loss", "muted"].flatMap((fg) =>
    ["bg", "s1"].map((bg) => ({ fg, bg, level: "ui" as const, where: "status dots" })),
  ),
  { fg: "live", bg: "live-soft", level: "ui", where: "Callout live icon" },
  { fg: "loss", bg: "loss-soft", level: "ui", where: "Callout loss icon" },
  { fg: "accent-text", bg: "accent-soft", level: "ui", where: "Callout info icon" },
  // Practice money (UI_SPEC §10.1): PRACTICE badge, practice callouts/banner, practice frame.
  ...["bg", "s1", "s3", "practice-soft"].map((bg) => ({
    fg: "practice",
    bg,
    level: "text" as const,
    where: "PRACTICE badge / practice text and icons",
  })),
  { fg: "practice-text", bg: "practice-soft", level: "text", where: "practice callout body" },
  { fg: "text", bg: "practice-soft", level: "text", where: "practice callout title" },
  { fg: "muted", bg: "practice-soft", level: "text", where: "practice callout meta" },
  { fg: "practice-line", bg: "bg", level: "ui", where: "practice frame / borders" },
  { fg: "practice-line", bg: "s1", level: "ui", where: "practice frame / borders" },
  { fg: "focus", bg: "practice-soft", level: "ui", where: "focus ring" },
  // Coach (UI_SPEC §10.1): dock accents, coach and proposal cards.
  ...["bg", "s1", "coach-soft"].map((bg) => ({
    fg: "coach",
    bg,
    level: "text" as const,
    where: "coach accents and icons",
  })),
  { fg: "coach-text", bg: "coach-soft", level: "text", where: "coach card body" },
  { fg: "text", bg: "coach-soft", level: "text", where: "coach card title" },
  { fg: "muted", bg: "coach-soft", level: "text", where: "coach card meta" },
  { fg: "coach-line", bg: "bg", level: "ui", where: "coach card borders" },
  { fg: "coach-line", bg: "s1", level: "ui", where: "coach card borders" },
  { fg: "focus", bg: "coach-soft", level: "ui", where: "focus ring" },
  // Non-text: input/control edges. Inputs are `--bg` with a `--line` border on `--s1` cards.
  { fg: "line", bg: "bg", level: "ui", where: "TextInput/Select/NumberInput border" },
  { fg: "line", bg: "s1", level: "ui", where: "TextInput/Select/NumberInput border" },
  { fg: "muted", bg: "bg", level: "ui", where: "input border on hover" },
  { fg: "loss", bg: "bg", level: "ui", where: "invalid input border" },
];

/**
 * Pairs that are below AA today and deliberately NOT fixed in P7-05, because fixing them would
 * visibly change the design (UI_SPEC §1). They are listed as open questions in
 * docs/notes/p7-05-a11y-audit.md. The test fails if one of these starts passing, so the list
 * stays honest.
 */
const DEFERRED = new Set<string>([
  // WCAG 1.4.11: input borders. Inputs also differ from the card by fill (--bg vs --s1) and
  // always have a visible label, but neither difference reaches 3:1.
  "line on bg",
  "line on s1",
]);

const THEMES = [":root"];

describe("token contrast (WCAG AA)", () => {
  for (const theme of THEMES) {
    const t = parseTokens(tokensCss, theme);

    it(`${theme}: every token referenced by a pairing exists`, () => {
      for (const p of PAIRS) {
        expect(t[p.fg], `--${p.fg}`).toMatch(/^#/);
        expect(t[p.bg], `--${p.bg}`).toMatch(/^#/);
      }
    });

    it(`${theme}: all used pairings meet AA (except the documented deferrals)`, () => {
      const failures: string[] = [];
      for (const p of PAIRS) {
        const key = `${p.fg} on ${p.bg}`;
        if (DEFERRED.has(key)) continue;
        const r = contrast(t[p.fg], t[p.bg]);
        if (r < MIN[p.level]) {
          failures.push(`${key}: ${r.toFixed(2)} < ${MIN[p.level]} (${p.level}; ${p.where})`);
        }
      }
      expect(failures).toEqual([]);
    });

    it(`${theme}: deferred pairings are still below AA (remove them from DEFERRED once fixed)`, () => {
      for (const key of DEFERRED) {
        const [fg, bg] = key.split(" on ");
        expect(contrast(t[fg], t[bg]), key).toBeLessThan(3);
      }
    });
  }
});

describe("practice and coach token ratios match UI_SPEC §10.1", () => {
  const t = parseTokens(tokensCss);
  it.each<[string, string, number]>([
    ["practice", "bg", 8.48],
    ["practice", "s1", 7.95],
    ["practice", "s3", 6.58],
    ["practice", "practice-soft", 7.26],
    ["practice-text", "practice-soft", 11.43],
    ["text", "practice-soft", 13.83],
    ["muted", "practice-soft", 6.25],
    ["practice-line", "bg", 3.29],
    ["practice-line", "s1", 3.08],
    ["coach", "bg", 9.58],
    ["coach", "s1", 8.98],
    ["coach", "coach-soft", 8.04],
    ["coach-text", "coach-soft", 12.54],
    ["text", "coach-soft", 13.56],
    ["muted", "coach-soft", 6.13],
    ["coach-line", "bg", 3.8],
    ["coach-line", "s1", 3.57],
  ])("%s on %s ≈ %s", (fg, bg, ratio) => {
    expect(contrast(t[fg], t[bg])).toBeCloseTo(ratio, 1);
  });
});

describe("contrast maths", () => {
  it("matches known WCAG reference values", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#ffffff", "#ffffff")).toBeCloseTo(1, 5);
    // #767676 on white is the classic 4.54:1 AA threshold grey.
    expect(contrast("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
  });

  it("resolves var() references (focus → accent-text)", () => {
    const t = parseTokens(":root {\n  --a: #123456;\n  --b: var(--a);\n}\n");
    expect(t.b).toBe("#123456");
  });
});
