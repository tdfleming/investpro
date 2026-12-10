// "About you" form (UI_SPEC §10.2 step 2). Every question is required; Rust's
// `validate_profile` is authoritative and its `details` keys (`goals`, `horizonYears`,
// `riskAnswers.priority`) map back onto these fields.
import { z } from "zod";
import type { InvestorGoal, InvestorProfile, InvestorProfileInput } from "../../lib/types";
import {
  HORIZON_OPTIONS,
  WELCOME_COPY,
  type HorizonChoice,
  type PriorityChoice,
} from "./welcomeCopy";

export type AboutFormValues = {
  goals: InvestorGoal[];
  horizon: HorizonChoice | "";
  experience: InvestorProfile["experience"] | "";
  drop20Reaction: InvestorProfile["drop20Reaction"] | "";
  priority: PriorityChoice | "";
  emergency: "yes" | "no" | "";
  debt: "yes" | "no" | "";
};

/** Unanswered ("") fails with "Choose an answer." (Rust's `validate_profile` message). */
const answered = (v: string) => v !== "";
const chosen = { message: WELCOME_COPY.chooseAnswer };

export const aboutFormSchema = z.object({
  goals: z
    .array(z.enum(["retirement", "house", "growth", "learning", "other"]))
    .min(1, WELCOME_COPY.chooseGoal),
  horizon: z.enum(["short", "mid", "long", ""]).refine(answered, chosen),
  experience: z.enum(["none", "some", "experienced", ""]).refine(answered, chosen),
  drop20Reaction: z
    .enum(["sell_all", "sell_some", "hold", "buy_more", ""])
    .refine(answered, chosen),
  priority: z.enum(["avoid_losses", "balance", "growth", ""]).refine(answered, chosen),
  emergency: z.enum(["yes", "no", ""]).refine(answered, chosen),
  debt: z.enum(["yes", "no", ""]).refine(answered, chosen),
});

export function emptyAboutForm(): AboutFormValues {
  return {
    goals: [],
    horizon: "",
    experience: "",
    drop20Reaction: "",
    priority: "",
    emergency: "",
    debt: "",
  };
}

/** Saved horizon → the choice it came from (other values pick the band they fall in). */
export function horizonChoice(years: number): HorizonChoice {
  if (years < 3) return "short";
  if (years <= 10) return "mid";
  return "long";
}

function priorityOf(answers: Record<string, string>): PriorityChoice | "" {
  const p = answers.priority;
  return p === "avoid_losses" || p === "balance" || p === "growth" ? p : "";
}

/** Prefills the form from a saved profile (coming back to the welcome flow). */
export function formFromProfile(p: InvestorProfile): AboutFormValues {
  return {
    goals: [...p.goals],
    horizon: horizonChoice(p.horizonYears),
    experience: p.experience,
    drop20Reaction: p.drop20Reaction,
    priority: priorityOf(p.riskAnswers),
    emergency: p.hasEmergencyFund ? "yes" : "no",
    debt: p.hasHighInterestDebt ? "yes" : "no",
  };
}

/** Validated form → `profile_save` input. Null if anything is unanswered. */
export function profileFromForm(v: AboutFormValues): InvestorProfileInput | null {
  const horizon = HORIZON_OPTIONS.find((h) => h.value === v.horizon);
  if (
    !horizon ||
    v.experience === "" ||
    v.drop20Reaction === "" ||
    v.priority === "" ||
    v.emergency === "" ||
    v.debt === ""
  ) {
    return null;
  }
  return {
    goals: [...v.goals],
    horizonYears: horizon.years,
    experience: v.experience,
    drop20Reaction: v.drop20Reaction,
    riskAnswers: { priority: v.priority },
    hasEmergencyFund: v.emergency === "yes",
    hasHighInterestDebt: v.debt === "yes",
  };
}

/** Rust `details` key → form field. */
export const ABOUT_DETAIL_FIELDS: Partial<Record<string, keyof AboutFormValues>> = {
  goals: "goals",
  horizonYears: "horizon",
  experience: "experience",
  drop20Reaction: "drop20Reaction",
  "riskAnswers.priority": "priority",
  hasEmergencyFund: "emergency",
  hasHighInterestDebt: "debt",
};

/** §10.2: show the readiness callout on "No" to savings or "Yes" to high-interest debt. */
export function showReadiness(v: Pick<AboutFormValues, "emergency" | "debt">): boolean {
  return v.emergency === "no" || v.debt === "yes";
}
