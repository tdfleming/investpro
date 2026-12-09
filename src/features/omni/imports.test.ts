// SAFETY.md S-13 / CLAUDE.md rule 4: Omni code never reaches an order-changing command
// itself. It may only hand off to the orders feature's UI (ticket batch, replace mode,
// CancelOrderButton), which keeps the normal preview → native dialog → submit flow.
import { describe, expect, it } from "vitest";

const sources = import.meta.glob(
  ["./**/*.ts", "./**/*.tsx", "!./**/*.test.ts", "!./**/*.test.tsx"],
  {
    query: "?raw",
    import: "default",
    eager: true,
  },
) as Record<string, string>;

/** ipc.ts wrappers that submit, preview-for-submit, cancel, replace or flip live trading. */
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
];

function ipcImports(source: string): string[] {
  const names: string[] = [];
  const re = /import\s*(?:type\s*)?\{([^}]*)\}\s*from\s*["'][./]*lib\/ipc["']/g;
  for (const m of source.matchAll(re)) {
    for (const raw of m[1].split(",")) {
      const name = raw
        .trim()
        .replace(/^type\s+/, "")
        .split(/\s+as\s+/)[0];
      if (name) names.push(name);
    }
  }
  return names;
}

describe("src/features/omni imports", () => {
  it("scans the Omni sources", () => {
    expect(Object.keys(sources).length).toBeGreaterThanOrEqual(6);
    expect(Object.keys(sources)).toContain("./ActionCard.tsx");
    // The parser really sees named ipc imports.
    expect(ipcImports(sources["./ActionCard.tsx"])).toContain("omniActionToDrafts");
    expect(ipcImports('import { submitBatch as s, type X } from "../../lib/ipc";')).toEqual([
      "submitBatch",
      "X",
    ]);
  });

  it.each(Object.entries(sources))("%s never imports a submit/cancel/replace wrapper", (_, src) => {
    const used = ipcImports(src);
    for (const name of FORBIDDEN) expect(used).not.toContain(name);
    // No namespace import of ipc (would hide what is used) and no direct Tauri invoke.
    expect(src).not.toMatch(/import\s*\*\s*as\s+\w+\s+from\s*["'][./]*lib\/ipc["']/);
    expect(src).not.toMatch(/@tauri-apps\/api\/core/);
    expect(src).not.toMatch(/\binvoke\s*\(/);
  });

  it("reaches orders only through the orders feature's UI hand-offs", () => {
    const all = Object.values(sources).join("\n");
    const ordersImports = [...all.matchAll(/from\s*["']\.\.\/orders\/([\w]+)["']/g)].map(
      (m) => m[1],
    );
    const allowed = new Set([
      "omniHandoff", // loads drafts into the ticket batch (validate_order only)
      "OrderRowActions", // CancelOrderButton (cancel_order + native dialog) and replaceBlockedReason
      "useTicketStore", // openReplace (replace mode; preview/submit stay in ReplaceTicket)
      "useOrderData", // read-only open orders
      "orderFormat", // display
      "ShortCallout", // display helpers
    ]);
    for (const mod of ordersImports) expect(allowed).toContain(mod);
  });

  it("reaches the screener only through its IPC-free hand-off (SAFETY.md §6: not run)", () => {
    const all = Object.values(sources).join("\n");
    const screenerImports = [...all.matchAll(/from\s*["']\.\.\/screener\/([\w]+)["']/g)].map(
      (m) => m[1],
    );
    expect(screenerImports).toContain("omniHandoff");
    for (const mod of screenerImports) expect(mod).toBe("omniHandoff");
    const handoff = import.meta.glob("../screener/omniHandoff.ts", {
      query: "?raw",
      import: "default",
      eager: true,
    }) as Record<string, string>;
    const src = Object.values(handoff)[0];
    expect(src).toBeDefined();
    expect(ipcImports(src)).toEqual([]);
    expect(src).not.toMatch(/\binvoke\s*\(/);
  });

  it("the hand-off module itself never previews or submits", () => {
    const handoff = import.meta.glob("../orders/omniHandoff.ts", {
      query: "?raw",
      import: "default",
      eager: true,
    }) as Record<string, string>;
    const src = Object.values(handoff)[0];
    expect(src).toBeDefined();
    const used = ipcImports(src);
    expect(used).toEqual(["validateOrder"]);
  });
});
