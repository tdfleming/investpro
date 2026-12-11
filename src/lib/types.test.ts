import { describe, expect, it } from "vitest";
import { isAppError, toAppError, type PreviewResult } from "./types";

describe("AppError helpers", () => {
  it("accepts the Rust error shape", () => {
    const err = { kind: "api", message: "Bad request", requestId: "ea0b1c2d" };
    expect(isAppError(err)).toBe(true);
    expect(toAppError(err)).toBe(err);
  });

  it("rejects unknown kinds and non-objects", () => {
    expect(isAppError({ kind: "nope", message: "x" })).toBe(false);
    expect(isAppError("boom")).toBe(false);
    expect(isAppError(null)).toBe(false);
  });

  it("wraps anything else as internal", () => {
    expect(toAppError(new Error("boom"))).toEqual({
      kind: "internal",
      message: "Something went wrong inside InvestPro. This is a bug; please report it.",
    });
  });
});

describe("PreviewResult.guided (IPC.md GuidedPreviewInfo, N3-02)", () => {
  it("matches the Rust shape: optional cool-off and acknowledgment, warnings always", () => {
    const res: PreviewResult = {
      token: "pv-1",
      expiresAt: "2026-12-10T15:01:00Z",
      entries: [],
      readyCount: 0,
      rejectedCount: 0,
      guided: {
        coolOffUntil: "2026-12-10T15:00:30.000Z",
        acknowledge: { symbol: "AAPL", weightAfterPct: "22.5", limitPct: "10", kind: "company" },
        warnings: ["day_trade_third"],
      },
    };
    expect(res.guided?.acknowledge?.kind).toBe("company");
    const pro: PreviewResult = { ...res, guided: undefined };
    expect(pro.guided).toBeUndefined();
  });
});
