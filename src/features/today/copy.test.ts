import { describe, expect, it } from "vitest";
import type { PlanHealthReason } from "../../lib/types";
import { displayName, fmtCalendarDate, HEALTH_TITLES, phraseReason, signedFigurePct } from "./copy";

const reason = (
  kind: PlanHealthReason["kind"],
  figures: Record<string, string>,
  extra: Partial<PlanHealthReason> = {},
): PlanHealthReason => ({ kind, severity: "warn", figures, ...extra });

const APPLE = "Apple (AAPL)";

describe("phraseReason (UI_SPEC §10.3, exact)", () => {
  it("drift, single companies", () => {
    expect(
      phraseReason(
        reason("drift", { bucket: "companies", nowPct: "31.5", targetPct: "20", bandPct: "5" }),
        APPLE,
      ),
    ).toBe("Single companies are 31.5% of your portfolio. Your plan says 20%.");
  });

  it("drift, core (the parallel sentence written for N1-09)", () => {
    expect(
      phraseReason(
        reason("drift", { bucket: "core", nowPct: "52.0", targetPct: "70", bandPct: "5" }),
        APPLE,
      ),
    ).toBe("Broad funds are 52.0% of your portfolio. Your plan says 70%.");
  });

  it("position_over_limit", () => {
    expect(
      phraseReason(
        reason("position_over_limit", { weightPct: "14.2", limitPct: "10", ceilingPct: "35" }),
        APPLE,
      ),
    ).toBe("Apple (AAPL) is 14.2% of your portfolio. Your limit is 10%.");
  });

  it("cash_low and cash_high", () => {
    const figures = { nowPct: "2.5", targetPct: "10", bandPct: "5" };
    expect(phraseReason(reason("cash_low", figures), APPLE)).toBe(
      "Cash is 2.5%. Your plan says 10%.",
    );
    expect(phraseReason(reason("cash_high", { ...figures, nowPct: "40.0" }), APPLE)).toBe(
      "Cash is 40.0%. Your plan says 10%.",
    );
  });

  it("big_move, signed with a real minus", () => {
    expect(phraseReason(reason("big_move", { changePct: "-6.1" }), APPLE)).toBe(
      "Apple (AAPL) moved −6.1% today.",
    );
    expect(phraseReason(reason("big_move", { changePct: "7" }), APPLE)).toBe(
      "Apple (AAPL) moved +7% today.",
    );
  });

  it("earnings_soon", () => {
    expect(phraseReason(reason("earnings_soon", { date: "2027-01-05" }), APPLE)).toBe(
      "Apple (AAPL) reports earnings on Jan 5, 2027.",
    );
  });

  it("unknown_order", () => {
    expect(phraseReason(reason("unknown_order", { count: "2" }), APPLE)).toBe(
      "An order's result isn't confirmed yet. Check Orders.",
    );
  });

  it("key_expiring (singular for one day)", () => {
    expect(phraseReason(reason("key_expiring", { days: "5" }), APPLE)).toBe(
      "Your ClearStreet key expires in 5 days.",
    );
    expect(phraseReason(reason("key_expiring", { days: "1" }), APPLE)).toBe(
      "Your ClearStreet key expires in 1 day.",
    );
  });

  it("history_short", () => {
    expect(phraseReason(reason("history_short", { days: "4" }, { severity: "info" }), APPLE)).toBe(
      "InvestPro has only 4 days of prices for Apple (AAPL), so some numbers aren't shown yet.",
    );
  });

  it("negative percent figures use U+2212", () => {
    expect(
      phraseReason(
        reason("drift", { bucket: "companies", nowPct: "-3.0", targetPct: "10", bandPct: "5" }),
        APPLE,
      ),
    ).toBe("Single companies are −3.0% of your portfolio. Your plan says 10%.");
  });
});

describe("helpers", () => {
  it("titles every status", () => {
    expect(HEALTH_TITLES).toEqual({
      on_track: "You're on track",
      slightly_off: "Slightly off your plan",
      needs_attention: "Needs your attention",
      no_plan: "No plan yet",
      unknown: "Can't check your plan right now",
    });
  });

  it("displayName puts the name first, ticker second", () => {
    expect(displayName("Apple Inc.", "AAPL")).toBe("Apple Inc. (AAPL)");
    expect(displayName(null, "AAPL")).toBe("AAPL");
    expect(displayName(undefined, undefined)).toBe("One of your holdings");
  });

  it("signedFigurePct", () => {
    expect(signedFigurePct("0")).toBe("0%");
    expect(signedFigurePct("+5.5")).toBe("+5.5%");
    expect(signedFigurePct(undefined)).toBe("—");
  });

  it("fmtCalendarDate", () => {
    expect(fmtCalendarDate("2026-12-10")).toBe("Dec 10, 2026");
    expect(fmtCalendarDate("soon")).toBe("soon");
  });
});
