// Guards for the safety tour (task P7-03):
// - it is informational only: no onboarding source may reach a trading or live-trading
//   command (CLAUDE.md rule 4, SAFETY.md S-1..S-4);
// - its copy matches UI_SPEC §6.4 word for word (the spec is the source of truth).
import { describe, expect, it } from "vitest";
import {
  BACK_LABEL,
  DONE_LABEL,
  NEXT_LABEL,
  REOPEN_NOTE,
  SETTINGS_BUTTON,
  SETTINGS_CARD_TITLE,
  SETTINGS_TEXT,
  SKIP_LABEL,
  TOUR_LABEL,
  TOUR_STEPS,
} from "./safetyTourCopy";

const sources = import.meta.glob(
  ["./**/*.ts", "./**/*.tsx", "!./**/*.test.ts", "!./**/*.test.tsx"],
  { query: "?raw", import: "default", eager: true },
) as Record<string, string>;

const specFiles = import.meta.glob("../../../docs/UI_SPEC.md", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

const FORBIDDEN = [
  "previewBatch",
  "submitBatch",
  "previewReplace",
  "submitReplace",
  "cancelOrder",
  "cancelAllOrders",
  "resubmitUnknownOrder",
  "setLiveTrading",
  "submitOptionInstruction",
  "invoke(",
  "lib/ipc",
];

const squash = (s: string) => s.replace(/\s+/g, " ").trim();

describe("safety tour guards", () => {
  it("onboarding code never reaches a trading command or raw IPC", () => {
    const files = Object.entries(sources);
    expect(files.length).toBeGreaterThanOrEqual(4);
    for (const [path, text] of files) {
      for (const name of FORBIDDEN) {
        expect(text.includes(name), `${path} mentions ${name}`).toBe(false);
      }
    }
  });

  it("copy matches UI_SPEC §6.4", () => {
    const raw = Object.values(specFiles)[0];
    expect(raw, "docs/UI_SPEC.md not found").toBeTypeOf("string");
    const all = squash(raw ?? "");
    const start = all.indexOf("### 6.4 Safety tour");
    const end = all.indexOf("## 7. Components");
    expect(start).toBeGreaterThan(-1);
    const section = all.slice(start, end);
    const strings = [
      TOUR_LABEL,
      SKIP_LABEL,
      BACK_LABEL,
      NEXT_LABEL,
      DONE_LABEL,
      REOPEN_NOTE,
      SETTINGS_CARD_TITLE,
      SETTINGS_TEXT,
      SETTINGS_BUTTON,
      ...TOUR_STEPS.flatMap((s) => [s.title, ...s.paragraphs]),
    ];
    for (const s of strings) {
      expect(section.includes(squash(s)), `UI_SPEC §6.4 is missing: ${s}`).toBe(true);
    }
  });
});
