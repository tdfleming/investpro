// Shared fixtures for the coach tests (not shipped: only *.test.tsx import this).
import type {
  AppError,
  CoachAnswer,
  CoachConsent,
  CoachResponseEvent,
  CoachRoute,
  CoachRouteSettings,
  CoachSettings,
  CoachStatus,
  ModeState,
} from "../../lib/types";
import { ROUTES } from "./copy";

export const INST = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
/** Not a real key; tests look for it in places it must never be. */
export const FAKE_KEY = "test-key-do-not-store";

export const GUIDED_PRACTICE: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: [],
  epoch: 1,
};
export const GUIDED_REAL: ModeState = { ...GUIDED_PRACTICE, money: "real" };

export const ON: CoachStatus = {
  enabled: true,
  consentedVersion: 1,
  currentConsentVersion: 1,
  keySet: true,
  optedOut: false,
  month: "2026-12",
  spent: "3.42",
  cap: "10.00",
  capReached: false,
  build: "mock",
};
/** First use: no consent, no key. */
export const NEW: CoachStatus = { ...ON, enabled: false, consentedVersion: null, keySet: false };

/** Was on with the text of version 1; the text is at version 2 now. */
export const TEXT_CHANGED: CoachStatus = { ...ON, enabled: false, currentConsentVersion: 2 };

export const CONSENT: CoachConsent = {
  version: 1,
  sent: [
    { item: "Your plan and your About you answers", detail: "" },
    { item: "Your holdings", detail: "names and tickers" },
  ],
  neverSent: ["Your ClearStreet API key"],
  provider: "Anthropic (Claude)",
  retentionNote: "Anthropic's own terms and data rules apply to what is sent.",
};

export const COACH_SETTINGS: CoachSettings = {
  monthlyCap: "10.00",
  routes: Object.fromEntries(
    ROUTES.map((r): [CoachRoute, CoachRouteSettings] => [
      r.route,
      { model: r.defaultModel, effort: "medium" },
    ]),
  ) as Record<CoachRoute, CoachRouteSettings>,
};

export function answer(overrides: Partial<CoachAnswer> = {}): CoachAnswer {
  return {
    answerId: "answer-1",
    route: "ask",
    model: "claude-opus-5-5",
    servedBy: "claude-opus-5-5",
    text: "It is **{{fig:w}}** of your portfolio [[c:c1]].",
    figures: {
      w: {
        value: "4.2",
        format: "pctRaw",
        label: "Share of portfolio",
        source: "positions",
        asOf: "2026-12-10",
      },
    },
    citations: [{ id: "c1", source: "positions", label: "Holdings", asOf: "2026-12-10" }],
    unverified: [],
    removedSentences: 0,
    asOf: "2026-12-10T15:00:00Z",
    cached: false,
    costUsd: "0.0123",
    ...overrides,
  };
}

export const event = (
  requestId: string,
  status: CoachResponseEvent["status"],
  extra: Partial<CoachResponseEvent> = {},
): CoachResponseEvent => ({ requestId, route: "ask", status, ...extra });
export const briefEvent = (
  requestId: string,
  status: CoachResponseEvent["status"],
  extra: Partial<CoachResponseEvent> = {},
): CoachResponseEvent => event(requestId, status, { route: "daily_brief", ...extra });

export const appError = (
  kind: AppError["kind"],
  message: string,
  details?: Record<string, string>,
): AppError => ({ kind, message, ...(details ? { details } : {}) });

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}
