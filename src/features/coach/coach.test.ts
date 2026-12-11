// N4-04: coach helpers, the advice-language rules (UI_SPEC §10.13), and that coach code
// can't reach an order-changing command (SAFETY.md C-3, C-4).
import { describe, expect, it } from "vitest";
import { createQueryClient } from "../../lib/queryClient";
import { ALERT_COPY } from "../alerts/AlertInWords";
import { DISCOVER_COPY } from "../discover/copy";
import { HOLDINGS_COPY } from "../holdings/copy";
import { FIT_COPY } from "../market/guided/PlanFitCard";
import { COACH_COPY, ROUTES, SUGGESTED, modelName, servedByAnother } from "./copy";
import { coachContext, parseScreen } from "./screenContext";
import { nearLimit, parseLimit, spendWidth } from "./spend";
import { INST } from "./testUtils";

describe("spend", () => {
  it("limits are compared as decimals", () => {
    expect(parseLimit("1")).toBe("1.00");
    expect(parseLimit("100.00")).toBe("100.00");
    for (const bad of ["", ".", "0.99", "100.01", "abc"]) expect(parseLimit(bad)).toBeNull();
  });

  it("the meter and bar never divide by zero or pass on odd text", () => {
    expect(nearLimit("0.80", "1.00")).toBe(true);
    expect(nearLimit("0.79", "1.00")).toBe(false);
    expect(nearLimit("1", "0")).toBe(false);
    expect(spendWidth("1", "0")).toBe("0%");
    expect(spendWidth("red;", "10")).toBe("0%");
  });
});

describe("models", () => {
  it("names and fallbacks", () => {
    expect(modelName("claude-haiku-5-5")).toBe("Claude Haiku 5.5");
    expect(modelName("something-else")).toBe("something-else");
    expect(servedByAnother("claude-opus-5-5", "claude-opus-5-5-20260901")).toBe(false);
    expect(servedByAnother("claude-opus-5-5", "claude-opus-4-8")).toBe(true);
  });
});

describe("screen context", () => {
  it("maps paths, resolves tickers the page has loaded, and leaves out what it can't", () => {
    const client = createQueryClient();
    expect(parseScreen("/settings").screen).toBe("other");
    expect(parseScreen("/constructor").screen).toBe("other");
    expect(coachContext(client, "/learn/etf-basics")).toEqual({
      screen: "learn",
      lessonId: "etf-basics",
    });
    expect(coachContext(client, "/trade")).toEqual({ screen: "trade" });
    expect(coachContext(client, "/instrument/AAPL")).toEqual({ screen: "instrument" });
    client.setQueryData(["instrument", "AAPL"], { id: INST });
    expect(coachContext(client, "/instrument/AAPL")).toEqual({
      screen: "instrument",
      instrumentId: INST,
    });
  });
});

describe("advice-language rules (UI_SPEC §10.13)", () => {
  const BANNED =
    /\b(you should (buy|sell|invest)|i('d)? recommend|my recommendation|(buy|sell|act) now|don't miss|guaranteed|can't lose|risk-free|sure thing|will (go up|go down|rise|fall)|price target|best stock|safe investment|you can't go wrong|get rich)\b/i;

  it("no coach string uses a banned phrase or an emoji", () => {
    const text = [COACH_COPY, FIT_COPY, DISCOVER_COPY, HOLDINGS_COPY, ALERT_COPY].flatMap((copy) =>
      Object.values(copy).map((v) =>
        typeof v === "string"
          ? v
          : Array.isArray(v)
            ? v.join(" ")
            : String((v as (...a: unknown[]) => unknown)("1", "x")),
      ),
    );
    text.push(...Object.values(SUGGESTED).flat(), ...ROUTES.map((r) => r.label));
    for (const t of text) {
      expect(t).not.toMatch(BANNED);
      expect(t).not.toMatch(/\p{Extended_Pictographic}/u);
    }
  });
});

describe("imports", () => {
  const sources = import.meta.glob(
    [
      "./*.{ts,tsx}",
      "../market/guided/*.tsx",
      "../settings/CoachCard.tsx",
      "../today/BriefCard.tsx",
      "../trade/CoachCheck.tsx",
      "../plan/CoachDraft.tsx",
      "../plan/usePlanStart.ts",
      "../discover/*.{ts,tsx}",
      "../alerts/*.{ts,tsx}",
      "../holdings/{HoldingsPage.tsx,rebalanceStore.ts}",
      "!../discover/*.test.{ts,tsx}",
      "!../alerts/*.test.{ts,tsx}",
      "!./*.test.{ts,tsx}",
      "!./testUtils.tsx",
      "!../market/guided/*.test.tsx",
    ],
    { query: "?raw", import: "default", eager: true },
  ) as Record<string, string>;

  it("never names a command that submits, previews, cancels or replaces, or renders HTML", () => {
    expect(Object.keys(sources).length).toBeGreaterThanOrEqual(17);
    for (const [path, src] of Object.entries(sources)) {
      expect(src, path).not.toMatch(
        /\b(previewBatch|submitBatch|previewReplace|submitReplace|cancelOrder|cancelAllOrders|resubmitUnknownOrder|setLiveTrading|submitOptionInstruction|paperSubmit|paperPreview|paperCancel)\b/,
      );
      expect(src, path).not.toMatch(
        /@tauri-apps\/api\/core|\binvoke\s*\(|import\s*\*|dangerouslySetInnerHTML|<a\b|console\.(log|info|warn|error|debug)/,
      );
      expect(src, path).not.toMatch(/parseFloat|Number\(/);
    }
  });

  it("the key never goes through a mutation or query (both keep their variables)", () => {
    const users = Object.entries(sources).filter(([, src]) => src.includes("coachSetKey("));
    expect(users.map(([path]) => path)).toEqual(["./KeyFields.tsx"]);
    expect(sources["./KeyFields.tsx"]).not.toMatch(/useMutation|useQuery|localStorage|create\(/);
  });
});
