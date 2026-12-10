// Plan screen copy. Strings marked "§10.2" are exact UI_SPEC text; the rest were written
// for N1-08 (grade-8 voice, §10.0; advice-language rules, §10.13) and are listed in the
// UI_SPEC §10.2 as-built note.
import type { PlanVersion, PlanWontDo } from "../../lib/types";

export const PLAN_COPY = {
  // §10.2
  title: "My plan",
  lead: "This is your plan. Guided mode uses it to check every trade. You can change it later.",
  badgeTemplate: "Starter plan",
  badgeCoach: "Drafted by the coach · check it",
  mixTitle: "Target mix",
  core: "Broad funds (core)",
  companies: "Single companies",
  cash: "Cash",
  mixHint: "Broad funds hold hundreds of companies in one investment.",
  /** `mixHint` split so "Broad funds" can carry the glossary chip (§10.16). */
  mixHintTerm: "Broad funds",
  mixHintRest: " hold hundreds of companies in one investment.",
  limitsTitle: "Limits",
  positionLimit: "Most in any one company",
  hardCeiling: "Never more than",
  coolOff: "Pause before orders bigger than",
  limitsHint:
    "These come from your plan. Guided mode won't let you go past the 'Never more than' line.",
  reviewTitle: "Review my plan every",
  month: "Month",
  quarter: "Quarter",
  wontTitle: "I won't",
  wontHint: "Guided mode keeps these off.",
  summaryTitle: "In my own words",
  accept: "Accept plan",
  saveDraft: "Save as draft",
  // N1-08 (invented)
  mixBarLabel: "Target mix",
  planName: "Plan name",
  summaryCount: (n: number) => `${n.toLocaleString("en-US")} of 4,000 characters`,
  accepted: "Plan accepted. Guided mode now checks your trades against it.",
  draftSaved: "Draft saved. It isn't used until you accept it.",
  fixFields: "Some fields need attention.",
  editingDraft: "You're editing a saved draft. It isn't used until you accept it.",
  noProfile: "Answer the About you questions first.",
  answerQuestions: "Answer the questions",
  versionsTitle: "Plan history",
  versionsEmpty: "No saved plans yet.",
  version: (n: number) => `Version ${n}`,
  colVersion: "VERSION",
  colTitle: "TITLE",
  colStatus: "STATUS",
  colSaved: "SAVED",
  colAccepted: "ACCEPTED",
} as const;

export const STATUS_LABEL: Record<PlanVersion["status"], string> = {
  draft: "DRAFT",
  accepted: "IN USE",
  superseded: "REPLACED",
};

/** §10.2 "I won't" items, in the order Rust stores them. */
export const WONT_DO_LABEL: Record<PlanWontDo, string> = {
  margin: "Margin",
  shorts: "Short selling",
  options: "Options",
  day_trading: "Day trading",
  otc: "OTC stocks",
};

/** Glossary id per "I won't" item (UI_SPEC §10.16), where one exists. */
export const WONT_DO_TERM: Partial<Record<PlanWontDo, string>> = {
  margin: "margin",
  shorts: "short-selling",
  options: "option",
  day_trading: "day-trade",
};
