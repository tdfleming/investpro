// First-run copy (UI_SPEC §10.2). Everything here is exact spec text except the entries
// under "N1-08 (invented)", which the UI_SPEC §10.2 as-built note lists.
import type { InvestorGoal, InvestorProfile } from "../../lib/types";

export const WELCOME_COPY = {
  step: (n: number) => `Step ${n} of 4`,
  skip: "Skip for now",
  // Step 1
  welcomeTitle: "Welcome to InvestPro",
  welcomeBody:
    "InvestPro helps you invest with a plan. You'll answer a few questions, make a simple plan, and practise with pretend money before using real money. It takes about 5 minutes.",
  getStarted: "Get started",
  // Step 2
  aboutTitle: "About you",
  goals: "What are you investing for?",
  horizon: "When might you need this money?",
  experience: "How much have you invested before?",
  drop20: "If your investments fell 20% in a month, what would you do?",
  priority: "Which matters more to you?",
  emergency: "Do you have savings for emergencies (about 3–6 months of costs)?",
  debt: "Do you owe money on credit cards or other high-interest loans?",
  readinessCallout:
    "Many people build emergency savings and pay off high-interest debt before investing. A credit card at 20% interest costs more than most investments earn. You can still continue.",
  continue: "Continue",
  yes: "Yes",
  no: "No",
  // Step 4 (N2-03)
  moneyTitle: "Start with practice money?",
  practiceTitle: "Practice (recommended)",
  practiceBody:
    "Trade with pretend money and live prices. Nothing is sent to ClearStreet. Switch to real money any time.",
  realTitle: "Real money",
  realBody: "Trades use your ClearStreet account. Every order still needs your confirmation.",
  finish: "Finish",
  // N1-08 (invented): client-side field messages match Rust's (`validate_profile`).
  chooseAnswer: "Choose an answer.",
  chooseGoal: "Choose at least one.",
  goalsHint: "Choose all that apply.",
} as const;

export const GOAL_OPTIONS: readonly { value: InvestorGoal; label: string }[] = [
  { value: "retirement", label: "Retirement" },
  { value: "house", label: "A home" },
  { value: "growth", label: "Growing my money" },
  { value: "learning", label: "Learning how investing works" },
  { value: "other", label: "Something else" },
];

/** "When might you need this money?" → `horizonYears` 2 / 7 / 15 (§10.2). */
export const HORIZON_OPTIONS = [
  { value: "short", label: "Less than 3 years", years: 2 },
  { value: "mid", label: "3–10 years", years: 7 },
  { value: "long", label: "More than 10 years", years: 15 },
] as const;
export type HorizonChoice = (typeof HORIZON_OPTIONS)[number]["value"];

export const EXPERIENCE_OPTIONS: readonly {
  value: InvestorProfile["experience"];
  label: string;
}[] = [
  { value: "none", label: "Never" },
  { value: "some", label: "A little" },
  { value: "experienced", label: "A lot" },
];

export const DROP20_OPTIONS: readonly {
  value: InvestorProfile["drop20Reaction"];
  label: string;
}[] = [
  { value: "sell_all", label: "Sell everything" },
  { value: "sell_some", label: "Sell some" },
  { value: "hold", label: "Wait it out" },
  { value: "buy_more", label: "Buy more" },
];

/**
 * `riskAnswers.priority` (src-tauri/resources/risk_questions.json). No command sends the
 * question set to the UI, so the ids and §10.2 labels are mirrored here.
 */
export const PRIORITY_OPTIONS = [
  { value: "avoid_losses", label: "Avoiding losses" },
  { value: "balance", label: "A balance" },
  { value: "growth", label: "Bigger growth, even with bigger drops" },
] as const;
export type PriorityChoice = (typeof PRIORITY_OPTIONS)[number]["value"];
