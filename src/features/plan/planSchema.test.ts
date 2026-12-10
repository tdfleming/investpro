// N1-08: the plan form mirrors Rust's `validate_plan` (same messages, same bounds).
import { describe, expect, it } from "vitest";
import type { PlanInput } from "../../lib/types";
import {
  formFromPlan,
  mixAddsTo100,
  normalizePct,
  pctError,
  planFormSchema,
  planFromForm,
  PLAN_MSG,
  WONT_DO,
} from "./planSchema";

const TEMPLATE: PlanInput = {
  title: "My plan",
  summary: "I invest for **retirement**.",
  targetMix: { corePct: "70", companiesPct: "20", cashPct: "10" },
  limits: { positionLimitPct: "10", hardCeilingPct: "35", coolOffOverPct: "20", driftBandPct: "5" },
  reviewEvery: "quarter",
  wontDo: [...WONT_DO],
  source: "template",
};

function issues(edit: (v: ReturnType<typeof formFromPlan>) => void) {
  const v = formFromPlan(TEMPLATE);
  edit(v);
  const r = planFormSchema.safeParse(v);
  return r.success
    ? {}
    : Object.fromEntries(r.error.issues.map((i) => [i.path.join("."), i.message]));
}

describe("plan schema", () => {
  it("accepts the template", () => {
    expect(issues(() => {})).toEqual({});
  });

  it("checks the mix adds to exactly 100 without floats", () => {
    expect(mixAddsTo100("33.33", "33.33", "33.34")).toBe(true);
    expect(mixAddsTo100("0.1", "0.2", "99.7")).toBe(true);
    expect(mixAddsTo100("70", "20", "5")).toBe(false);
    expect(mixAddsTo100("70", "", "30")).toBeNull();
    expect(
      issues((v) => {
        v.targetMix.cashPct = "5";
      }),
    ).toEqual({ "root.mix": PLAN_MSG.mixSum });
  });

  it("uses Rust's range messages and the position limit as the ceiling's floor", () => {
    expect(pctError("1", "2", "20")).toBe("Use a number from 2 to 20.");
    expect(pctError("abc", "2", "20")).toBe("Enter a number.");
    expect(pctError("1e2", "0", "100")).toBe("Enter a number.");
    expect(
      issues((v) => {
        v.limits.positionLimitPct = "12.50";
        v.limits.hardCeilingPct = "11";
      }),
    ).toEqual({ "limits.hardCeilingPct": "Use a number from 12.5 to 35." });
    expect(
      issues((v) => {
        v.limits.coolOffOverPct = "4";
        v.limits.driftBandPct = "16";
      }),
    ).toEqual({
      "limits.coolOffOverPct": "Use a number from 5 to 20.",
      "limits.driftBandPct": "Use a number from 2 to 15.",
    });
  });

  it("checks title and summary length", () => {
    expect(issues((v) => (v.title = "  "))).toEqual({ title: PLAN_MSG.title });
    expect(issues((v) => (v.title = "x".repeat(81)))).toEqual({ title: PLAN_MSG.titleLong });
    expect(issues((v) => (v.summary = "x".repeat(4001)))).toEqual({
      summary: PLAN_MSG.summaryLong,
    });
  });

  it("normalises like Rust's pct_text", () => {
    expect(normalizePct("10.50")).toBe("10.5");
    expect(normalizePct("20.0")).toBe("20");
    expect(normalizePct("7")).toBe("7");
  });

  it("builds a PlanInput with every 'I won't' item and trimmed strings", () => {
    const v = formFromPlan(TEMPLATE);
    v.title = "  Mine ";
    v.targetMix.corePct = " 70 ";
    expect(planFromForm(v, "user")).toEqual({
      ...TEMPLATE,
      title: "Mine",
      source: "user",
    });
  });
});
