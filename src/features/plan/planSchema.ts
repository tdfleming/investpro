// Plan form validation (UI_SPEC §10.2 step 3, IPC.md `plan_save_draft`). Mirrors
// `validate_plan` in src-tauri/src/guided/plan.rs rule for rule, with the same messages and
// the same `details` keys as field paths; Rust is authoritative. Percents stay strings and
// are compared exactly with scaled bigints (CLAUDE.md rule 3: never a float).
import { z } from "zod";
import { compareDecimal, fromScaled, toScaled } from "../../lib/decimal";
import type { PlanInput, PlanWontDo } from "../../lib/types";

export const PLAN_MSG = {
  title: "Give your plan a title.",
  titleLong: "Use 80 characters or fewer.",
  summaryLong: "Use 4,000 characters or fewer.",
  number: "Enter a number.",
  mixSum: "These must add up to 100%.",
} as const;

export const SUMMARY_MAX = 4_000;
const TITLE_MAX = 80;

/** Fixed order Rust stores `wontDo` in; Guided mode keeps all five on. */
export const WONT_DO: readonly PlanWontDo[] = ["margin", "shorts", "options", "day_trading", "otc"];

/** SAFETY.md §9.1 bounds (as decimal strings). */
export const BOUNDS = {
  positionLimitPct: { lo: "2", hi: "20" },
  hardCeilingMax: "35",
  coolOffOverPct: { lo: "5", hi: "20" },
  driftBandPct: { lo: "2", hi: "15" },
} as const;

// Plain decimal, like Rust's `parse_pct`: digits with an optional fraction, no sign or exponent.
const PCT_RE = /^(?:\d+(?:\.\d*)?|\.\d+)$/;

/** True when `s` is a percent string Rust would parse (sign aside). */
export function isPct(s: string): boolean {
  return PCT_RE.test(s.trim());
}

/** "10.50" → "10.5", "20.0" → "20" (Rust's `pct_text`). Non-decimals come back unchanged. */
export function normalizePct(s: string): string {
  const scaled = toScaled(s);
  if (scaled === null) return s;
  const text = fromScaled(scaled);
  return text.includes(".") ? text.replace(/0+$/, "").replace(/\.$/, "") : text;
}

export function rangeMessage(lo: string, hi: string): string {
  return `Use a number from ${normalizePct(lo)} to ${normalizePct(hi)}.`;
}

/** The field error for a percent in `lo..=hi`, or null. */
export function pctError(raw: string, lo: string, hi: string): string | null {
  if (!isPct(raw)) return PLAN_MSG.number;
  if (compareDecimal(raw, lo) === -1 || compareDecimal(raw, hi) === 1) return rangeMessage(lo, hi);
  return null;
}

/** Exact sum of the three mix strings == 100 (null when any isn't a number). */
export function mixAddsTo100(core: string, companies: string, cash: string): boolean | null {
  const parts = [core, companies, cash].map((s) => (isPct(s) ? toScaled(s) : null));
  if (parts.some((p) => p === null)) return null;
  const sum = parts.reduce<bigint>((a, b) => a + (b ?? 0n), 0n);
  return sum === toScaled("100");
}

export type PlanFormValues = {
  title: string;
  summary: string;
  targetMix: { corePct: string; companiesPct: string; cashPct: string };
  limits: {
    positionLimitPct: string;
    hardCeilingPct: string;
    coolOffOverPct: string;
    driftBandPct: string;
  };
  reviewEvery: "month" | "quarter";
};

const pct = z.string();

export const planFormSchema = z
  .object({
    title: z.string(),
    summary: z.string(),
    targetMix: z.object({ corePct: pct, companiesPct: pct, cashPct: pct }),
    limits: z.object({
      positionLimitPct: pct,
      hardCeilingPct: pct,
      coolOffOverPct: pct,
      driftBandPct: pct,
    }),
    reviewEvery: z.enum(["month", "quarter"]),
  })
  .superRefine((v, ctx) => {
    const add = (path: (string | number)[], message: string) =>
      ctx.addIssue({ code: "custom", path, message });

    const title = v.title.trim();
    if (title === "") add(["title"], PLAN_MSG.title);
    else if ([...title].length > TITLE_MAX) add(["title"], PLAN_MSG.titleLong);
    if ([...v.summary].length > SUMMARY_MAX) add(["summary"], PLAN_MSG.summaryLong);

    const mixKeys = ["corePct", "companiesPct", "cashPct"] as const;
    let mixOk = true;
    for (const key of mixKeys) {
      const err = pctError(v.targetMix[key], "0", "100");
      if (err) {
        add(["targetMix", key], err);
        mixOk = false;
      }
    }
    if (
      mixOk &&
      mixAddsTo100(v.targetMix.corePct, v.targetMix.companiesPct, v.targetMix.cashPct) === false
    ) {
      // Not one input's error: shown under the mix group as react-hook-form's `root.mix`.
      add(["root", "mix"], PLAN_MSG.mixSum);
    }

    const l = v.limits;
    const positionErr = pctError(
      l.positionLimitPct,
      BOUNDS.positionLimitPct.lo,
      BOUNDS.positionLimitPct.hi,
    );
    if (positionErr) add(["limits", "positionLimitPct"], positionErr);
    // Like Rust: the ceiling's lower bound is the position limit, or 2 when that's invalid.
    const ceilingLo = positionErr ? BOUNDS.positionLimitPct.lo : l.positionLimitPct;
    const ceilingErr = pctError(l.hardCeilingPct, ceilingLo, BOUNDS.hardCeilingMax);
    if (ceilingErr) add(["limits", "hardCeilingPct"], ceilingErr);
    const coolErr = pctError(l.coolOffOverPct, BOUNDS.coolOffOverPct.lo, BOUNDS.coolOffOverPct.hi);
    if (coolErr) add(["limits", "coolOffOverPct"], coolErr);
    const bandErr = pctError(l.driftBandPct, BOUNDS.driftBandPct.lo, BOUNDS.driftBandPct.hi);
    if (bandErr) add(["limits", "driftBandPct"], bandErr);
  });

export function formFromPlan(plan: PlanInput): PlanFormValues {
  return {
    title: plan.title,
    summary: plan.summary,
    targetMix: { ...plan.targetMix },
    limits: { ...plan.limits },
    reviewEvery: plan.reviewEvery,
  };
}

/** Form → `PlanInput`. `wontDo` is always all five in Guided mode. */
export function planFromForm(values: PlanFormValues, source: PlanInput["source"]): PlanInput {
  return {
    title: values.title.trim(),
    summary: values.summary,
    targetMix: {
      corePct: values.targetMix.corePct.trim(),
      companiesPct: values.targetMix.companiesPct.trim(),
      cashPct: values.targetMix.cashPct.trim(),
    },
    limits: {
      positionLimitPct: values.limits.positionLimitPct.trim(),
      hardCeilingPct: values.limits.hardCeilingPct.trim(),
      coolOffOverPct: values.limits.coolOffOverPct.trim(),
      driftBandPct: values.limits.driftBandPct.trim(),
    },
    reviewEvery: values.reviewEvery,
    wontDo: [...WONT_DO],
    source,
  };
}

/** Rust `details` key → form field path. `targetMix` (the sum) lands under the mix group. */
export const PLAN_DETAIL_FIELDS = {
  title: "title",
  summary: "summary",
  targetMix: "root.mix",
  "targetMix.corePct": "targetMix.corePct",
  "targetMix.companiesPct": "targetMix.companiesPct",
  "targetMix.cashPct": "targetMix.cashPct",
  "limits.positionLimitPct": "limits.positionLimitPct",
  "limits.hardCeilingPct": "limits.hardCeilingPct",
  "limits.coolOffOverPct": "limits.coolOffOverPct",
  "limits.driftBandPct": "limits.driftBandPct",
} as const;

export type PlanFieldPath = (typeof PLAN_DETAIL_FIELDS)[keyof typeof PLAN_DETAIL_FIELDS];
