// Every coach string (docs/UI_SPEC.md §10.2, §10.3, §10.5, §10.6, §10.9, §10.10, §10.13). Strings the spec gives are
// exact; the rest are listed under "As built" there.
import type { CoachModel, CoachRoute, CoachScreenContext } from "../../lib/types";

export const COACH_COPY = {
  title: "Coach",
  open: "Open the coach",
  close: "Close the coach",
  resize: "Resize coach panel",
  tabs: "Assistants",
  omniTab: "Ask ClearStreet Omni",

  notSetUp:
    "The coach explains numbers, terms and how trades fit your plan. It uses Claude, an AI from Anthropic, with your own API key.",
  setUp: "Set up the coach",
  turnOn: "Turn on the coach",

  suggestOnly: "The coach only suggests. Nothing happens until you review and confirm.",
  dismiss: "Dismiss",

  task: "What to do with the coach",
  askTask: "Ask a question",
  alertTask: "Set an alert",
  conversation: "Coach conversation",
  composer: "Ask the coach",
  send: "Send question",
  suggestions: "Suggested questions",
  tooLong: "That question is too long. Keep it under 4,000 characters.",
  stillAnswering: "The coach is still answering",
  thinking: "Getting an answer…",
  lookingUp: (tool: string) => `Looking up ${tool}…`,
  stop: "Stop",
  stopping: "Stopping…",
  stopped: "Stopped. This answer still counts toward your monthly limit.",
  answered: "The coach answered.",
  sources: "Sources",
  answeredBy: (model: string) => `Answered by ${model}`,
  feedbackHint: "Saved on this computer only.",
  explain: (term: string) => `What does "${term}" mean?`,

  unavailable: "Coach unavailable. Try again in a moment.",
  refused: "The coach can't help with that one.",
  capReached: (cap: string) =>
    `You've reached this month's coach limit of ${cap}. Change it in Settings.`,
  openSettings: "Open Settings",
  spend: (spent: string, cap: string) => `This month: ${spent} of ${cap}`,
  disclaimer:
    "Educational only, not investment advice. The coach can be wrong; check the numbers and sources.",

  consentTitle: "Turn on the coach?",
  consentIntro:
    "The coach sends some of your information to Anthropic, the company that makes Claude, to answer your questions. Here is exactly what is sent:",
  sentHeading: "Sent when it's needed for an answer",
  neverHeading: "Never sent",
  legal: "anthropic.com/legal",
  reviewTitle: "What the coach sends",
  textChanged: "The consent text changed. Please review it again.",
  done: "Done",
  notNow: "Not now",
  turningOn: "Turning on…",
  nowOn: "The coach is on.",
  mockBuild: "Mock build: answers come from a fake coach, not Claude.",
  fakeCoach: "Fake coach (mock build). Answers don't come from Claude.",
  keyHeading: "Your Anthropic API key",
  keyLabel: "Anthropic API key",
  keyHint:
    "Create one at console.anthropic.com, for a single workspace. It's stored in your system keychain and never shown again.",
  keyFileHint:
    "Create one at console.anthropic.com, for a single workspace. It's stored in an encrypted file on this computer and never shown again.",
  keyEmpty: "Paste your Anthropic API key.",
  keySaved: "Your Anthropic API key is already saved.",
  passphrase: "Passphrase",
  passphraseHint: "The one you enter when InvestPro starts.",
  limitLabel: "Monthly limit",
  limitHint: "The coach stops for the rest of the month when it reaches this. Choose $1 to $100.",
  limitRange: "Enter an amount from $1 to $100.",
  /** UI_SPEC §10.10: the answers asked for without a button press, next to the limit. */
  autoAnswersTitle: "Asked for without a button press (each counts toward the limit):",
  autoAnswers: [
    "the note when the trade check opens",
    "a plan draft when an empty plan form opens",
    "the summary on a company page",
    'reading the note of a trade whose reason is "Other"',
  ],
  limitNotSaved: (message: string) =>
    `The coach is on, but your monthly limit wasn't saved. ${message}`,

  status: "Coach:",
  on: "On",
  off: "Off",
  saveLimit: "Save limit",
  models: "Models",
  modelFor: (route: string) => `Model for ${route}`,
  modelDefault: "(default)",
  replaceKey: "Replace key…",
  saveKey: "Save key",
  savingKey: "Checking the key…",
  keyReplaced: "Your new key is saved.",
  cancel: "Cancel",
  removeKey: "Remove key…",
  turnOff: "Turn off the coach",
  review: "Review what's sent",
  usageHint: "Usage is counted from Anthropic's replies. Your Anthropic bill is the final word.",

  getBrief: "Get today's brief",
  briefPrepared: (time: string) => `Prepared ${time} · from your holdings, news and events`,
  briefReady: "Today's brief is ready.",
  briefRefreshHint: "Makes a new brief. It counts toward your monthly limit.",

  /** Invented (N6-02). */
  reviewReady: "Your monthly review is ready.",

  checkTitle: "The coach's note",
  checkLoading: "The coach is reading these checks. You don't have to wait for it.",
  checkUnavailable: "Coach unavailable. These checks still apply.",
  checkReplaced: "These checks are new. The coach hasn't read them yet.",
  checkAsk: "Ask the coach",
  checkReviewLeaves: "Reviewing it leaves this trade. You'd start it again.",

  planDrafting: "The coach is drafting your plan. It can take a minute.",
  planUseStarter: "Use the starter plan now",
  planStillDrafting: "The coach is still drafting your plan. You can keep going without it.",
  planDraftReady: "The coach's draft is ready. Using it replaces what's on this page.",
  planUseDraft: "Use the coach's draft",
  planDraftFailed: "The coach couldn't draft a plan, so this is the starter plan.",

  companyTitle: "In plain English",
  whatItIs: (text: string) => `What it is: ${text}`,
  companyLoading: "The coach is writing this summary. It can take a minute.",
  companyStopped: "This summary was stopped before it was ready.",
  prepared: (date: string) => `Prepared ${date}`,
  refresh: "Refresh",
  refreshing: "Refreshing…",
  refreshHint: "Makes a new summary. It counts toward your monthly limit.",
  tryAgain: "Try again",
  notARecommendation: "Not a recommendation to buy or sell.",
  companyData: "From ClearStreet's company data.",
  noDescription: "ClearStreet has no description of this company.",
} as const;

/** UI_SPEC §10.9: up to three questions for the screen the user is on. */
export const SUGGESTED: Partial<Record<CoachScreenContext["screen"], readonly string[]>> = {
  today: ["What changed in my holdings today?", "Am I on track with my plan?"],
  instrument: [
    "What does this company do?",
    "Why did this move today?",
    "How would this fit my plan?",
  ],
  trade: ["Is this a lot of risk for me?"],
  journal: ["What patterns do you see in my trades?"],
  learn: ["Explain this in simpler words."],
};

/** Settings order. UI_SPEC §10.10 names the four Haiku routes; the other names are ours. */
export const ROUTES: readonly { route: CoachRoute; label: string; defaultModel: CoachModel }[] = [
  { route: "ask", label: "Ask the coach", defaultModel: "claude-opus-5-5" },
  { route: "explain_term", label: "Explain a term", defaultModel: "claude-haiku-5-5" },
  { route: "company_summary", label: "Company summary", defaultModel: "claude-opus-5-5" },
  { route: "pretrade_review", label: "Check before a trade", defaultModel: "claude-opus-5-5" },
  { route: "daily_brief", label: "Daily brief", defaultModel: "claude-opus-5-5" },
  { route: "monthly_review", label: "Monthly review", defaultModel: "claude-opus-5-5" },
  { route: "nl_screener", label: "Find stocks in words", defaultModel: "claude-haiku-5-5" },
  { route: "nl_alert", label: "Alert in words", defaultModel: "claude-haiku-5-5" },
  { route: "rebalance", label: "Rebalance", defaultModel: "claude-opus-5-5" },
  { route: "plan_draft", label: "Plan draft", defaultModel: "claude-opus-5-5" },
  { route: "trade_reason_tag", label: "Tag trade reason", defaultModel: "claude-haiku-5-5" },
  { route: "thesis_revisit", label: "Look back at your reasons", defaultModel: "claude-opus-5-5" },
];

export const MODELS: readonly { value: CoachModel; label: string }[] = [
  { value: "claude-opus-5-5", label: "Claude Opus 5.5" },
  { value: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
  { value: "claude-haiku-5-5", label: "Claude Haiku 5.5" },
];

/** "claude-opus-4-8" or a dated "claude-opus-4-8-20260901" → "Claude Opus 4.8". */
export function modelName(id: string): string {
  const m = /^claude-([a-z]+)-(\d+)-(\d{1,2})(?:-\d{8})?$/.exec(id);
  if (!m) return id;
  return `Claude ${m[1].charAt(0).toUpperCase()}${m[1].slice(1)} ${m[2]}.${m[3]}`;
}

/** True only after a fallback: a dated id of the model asked for is still that model. */
export function servedByAnother(asked: CoachModel, servedBy: string): boolean {
  return servedBy !== "" && modelName(servedBy) !== modelName(asked);
}
