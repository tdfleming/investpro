// Coach data and actions (IPC.md `commands/coach.rs`). Anything that sends a request to
// Anthropic costs the user money, so those calls run only from an explicit action (or from
// opening a company page, see `useCompanySummary`) and are never retried or refetched by
// TanStack Query. The API key isn't handled here: it must never reach a cache (mutations keep
// their variables), see `KeyField.tsx` and `ConsentPage.tsx`.
import {
  useIsMutating,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { useMemo } from "react";
import { useLocation } from "react-router-dom";
import type { AskCoachAboutTerm } from "../../components";
import { announce } from "../../lib/announce";
import { useTauriEvent } from "../../lib/events";
import {
  coachAsk,
  coachCancel,
  coachCompanySummary,
  coachConsentText,
  coachDailyBrief,
  coachExplainTerm,
  coachGetSettings,
  coachMonthlyReview,
  coachPlanDraft,
  coachPretradeReview,
  coachStatus,
  coachUpdateSettings,
} from "../../lib/ipc";
import {
  toAppError,
  type AppErrorKind,
  type CoachAnswer,
  type CoachScreenContext,
  type CoachSettingsPatch,
  type CoachStatus,
} from "../../lib/types";
import { useOmniStore } from "../omni/omniStore";
import { useMode } from "../shell/modeStore";
import {
  clearCoachConversation,
  findTurn,
  isRunning,
  turnForEvent,
  useCoachStore,
  type CoachTurn,
} from "./coachStore";
import { COACH_COPY } from "./copy";
import { coachContext } from "./screenContext";

export const coachStatusKey = ["coach", "status"] as const;
export const coachSettingsKey = ["coach", "settings"] as const;
export const coachConsentKey = ["coach", "consent-text"] as const;

/** Guided mode only: Pro never asks for the coach's status. Local and free. */
export function useCoachStatus() {
  const guided = useMode() === "guided";
  return useQuery({ queryKey: coachStatusKey, queryFn: () => coachStatus(), enabled: guided });
}

export function useCoachEnabled(): boolean {
  const guided = useMode() === "guided";
  return useCoachStatus().data?.enabled === true && guided;
}

/** Off only because what is sent has changed since the user accepted it. */
export function consentTextChanged(status: CoachStatus | undefined): boolean {
  return (
    status !== undefined &&
    !status.optedOut &&
    status.consentedVersion !== null &&
    status.consentedVersion !== status.currentConsentVersion
  );
}

/** Stores the `CoachStatus` a command returned (a read already running would be older). */
export function applyCoachStatus(queryClient: QueryClient, status: CoachStatus): void {
  void queryClient.cancelQueries({ queryKey: coachStatusKey });
  queryClient.setQueryData(coachStatusKey, status);
}

/** The spend meter moved. */
export function refreshCoachStatus(queryClient: QueryClient): void {
  void queryClient.invalidateQueries({ queryKey: coachStatusKey });
}

export function useCoachConsentText() {
  return useQuery({
    queryKey: coachConsentKey,
    queryFn: () => coachConsentText(),
    staleTime: Infinity,
  });
}

export function useCoachSettings() {
  return useQuery({ queryKey: coachSettingsKey, queryFn: () => coachGetSettings() });
}

export function useUpdateCoachSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (patch: CoachSettingsPatch) => coachUpdateSettings(patch),
    onSuccess: (settings) => {
      queryClient.setQueryData(coachSettingsKey, settings);
      // The limit is part of the status too.
      refreshCoachStatus(queryClient);
    },
  });
}

/** What went wrong, as shown under the question and read out; null when nothing did. */
export function turnProblem(turn: CoachTurn): string | null {
  if (turn.phase === "refused") return COACH_COPY.refused;
  if (turn.phase === "error") return turn.error?.message ?? COACH_COPY.unavailable;
  return null;
}

/** One sentence when an answer ends; the streamed text itself is never read out. */
function announceEnd(turn: CoachTurn | undefined): void {
  if (!turn || isRunning(turn)) return;
  if (turn.phase === "cancelled") announce(COACH_COPY.stopped);
  else {
    const ready =
      turn.kind === "brief"
        ? COACH_COPY.briefReady
        : turn.kind === "review"
          ? COACH_COPY.reviewReady
          : COACH_COPY.answered;
    announce(turnProblem(turn) ?? ready);
  }
}

/**
 * Mount once (in the Shell): `coach-response` events update their turn, a final one refreshes
 * the spend meter, and a mode or money change clears the conversation (Rust does too).
 */
export function useCoachResponses(): void {
  const queryClient = useQueryClient();
  useTauriEvent("coach-response", (event) => {
    const before = turnForEvent(event);
    useCoachStore.getState().receive(event);
    if (event.status === "streaming" || event.status === "tool") return;
    refreshCoachStatus(queryClient);
    if (before && isRunning(before)) announceEnd(turnForEvent(event));
  });
  useTauriEvent("mode-changed", clearCoachConversation);
}

/** Sends a question. Does nothing while another answer is on its way. */
export async function askCoach(
  queryClient: QueryClient,
  question: string,
  context: CoachScreenContext,
): Promise<void> {
  const store = useCoachStore.getState();
  if (question.trim() === "") return;
  if (store.turns.some((t) => t.kind === "ask" && isRunning(t))) return;
  // A question right after "Ask the coach about this" is about that term: Rust's conversation
  // doesn't include the term's answer.
  const previous = store.turns[store.turns.length - 1];
  const termId = context.termId ?? previous?.termId;
  const conversationId = store.conversationId ?? undefined;
  const id = store.begin({ kind: "ask", question });
  try {
    const started = await coachAsk({
      ...(conversationId ? { conversationId } : {}),
      text: question,
      context: termId ? { ...context, termId } : context,
    });
    await requestStarted(queryClient, id, started);
  } catch (e) {
    // Rust may have dropped this conversation: the next question starts a new one.
    if (requestFailed(queryClient, id, e) === "validation") {
      useCoachStore.getState().forgetConversationId();
    }
  }
}

/** A streaming command replied with its request id. */
async function requestStarted(
  queryClient: QueryClient,
  id: string,
  started: { requestId: string; conversationId?: string },
): Promise<void> {
  const attached = useCoachStore.getState().attach(id, started);
  const turn = findTurn(id);
  if (!attached) {
    // Cleared while sending: nobody will see this answer, so don't let it run on.
    void coachCancel(started.requestId).catch(() => undefined);
  } else if (turn && !isRunning(turn)) {
    announceEnd(turn);
    refreshCoachStatus(queryClient);
  } else if (turn?.stopRequested) {
    await stopCoach(id).catch(() => undefined);
  }
}

/** The command itself failed. Returns the kind of error, or null when its turn is gone. */
function requestFailed(queryClient: QueryClient, id: string, e: unknown): AppErrorKind | null {
  const error = toAppError(e);
  if (!findTurn(id)) return null;
  useCoachStore
    .getState()
    .patch(
      id,
      error.kind === "cancelled_by_user" ? { phase: "cancelled" } : { phase: "error", error },
    );
  announceEnd(findTurn(id));
  refreshCoachStatus(queryClient);
  return error.kind;
}

/**
 * "Get today's brief", or "Refresh" when `shown` is the brief on screen (UI_SPEC §10.3). The
 * brief lives in the store: leaving Today neither stops it nor asks again.
 */
export async function askBrief(queryClient: QueryClient, shown: CoachAnswer | null): Promise<void> {
  await askStored(queryClient, { kind: "brief" }, shown, (refresh) =>
    refresh ? coachDailyBrief(true) : coachDailyBrief(),
  );
}

/**
 * "Review {Month}", or "Refresh" when `shown` is that month's review on screen (UI_SPEC §10.8).
 * Like the brief, it lives in the store: leaving the Journal neither stops it nor asks again.
 */
export async function askMonthlyReview(
  queryClient: QueryClient,
  month: string,
  shown: CoachAnswer | null,
): Promise<void> {
  await askStored(queryClient, { kind: "review", month }, shown, (refresh) =>
    refresh ? coachMonthlyReview(month, true) : coachMonthlyReview(month),
  );
}

/** The brief or the review: a stored answer at once, or a stream in `coach-response`. */
async function askStored(
  queryClient: QueryClient,
  turn: { kind: "brief" | "review"; month?: string },
  shown: CoachAnswer | null,
  call: (refresh: boolean) => Promise<{ cached: CoachAnswer } | { requestId: string }>,
): Promise<void> {
  const store = useCoachStore.getState();
  const current = turn.kind === "brief" ? store.brief : store.review;
  if (current && isRunning(current)) return;
  const id = store.begin({ ...turn, question: "" });
  // Kept until a new one is done, so a failed refresh loses nothing.
  store.patch(id, { answer: shown });
  try {
    const result = await call(shown !== null);
    if ("requestId" in result) {
      await requestStarted(queryClient, id, result);
    } else if (findTurn(id)) {
      useCoachStore.getState().patch(id, { phase: "done", answer: result.cached });
      announceEnd(findTurn(id));
    }
  } catch (e) {
    requestFailed(queryClient, id, e);
  }
}

/** Stop. Rejects with Rust's error when the answer couldn't be stopped. */
export async function stopCoach(turnId: string): Promise<void> {
  const turn = findTurn(turnId);
  if (!turn || !isRunning(turn)) return;
  if (turn.requestId === null) {
    useCoachStore.getState().patch(turnId, { stopRequested: true });
    return;
  }
  try {
    await coachCancel(turn.requestId);
  } catch (e) {
    useCoachStore.getState().patch(turnId, { stopRequested: false });
    throw e;
  }
  // Normally the `cancelled` event has ended it; don't wait for one that never comes.
  const now = findTurn(turnId);
  if (now && isRunning(now)) {
    useCoachStore.getState().patch(turnId, { phase: "cancelled", toolLabel: null });
    announceEnd(findTurn(turnId));
  }
}

/** Opens the coach dock at its question box. Asks nothing by itself. */
export function openCoachDock(): void {
  if (useOmniStore.getState().view === "consent") useOmniStore.getState().showChat();
  useOmniStore.getState().setOpen(true);
  const store = useCoachStore.getState();
  store.selectTab("coach");
  store.focusComposer();
}

/** "Ask the coach about this" on a glossary term: the answer shows in the coach dock. */
export async function explainTerm(
  queryClient: QueryClient,
  termId: string,
  term: string,
  context: CoachScreenContext,
): Promise<void> {
  openCoachDock();
  const store = useCoachStore.getState();
  if (store.turns.some((t) => t.termId === termId && isRunning(t))) return;
  const id = store.begin({ kind: "term", termId, question: COACH_COPY.explain(term) });
  try {
    const answer = await coachExplainTerm(termId, { ...context, termId });
    useCoachStore.getState().patch(id, { phase: "done", answer });
  } catch (e) {
    useCoachStore.getState().patch(id, { phase: "error", error: toAppError(e) });
  }
  announceEnd(findTurn(id));
  refreshCoachStatus(queryClient);
}

/** For `TermCoachContext`: null (no button) unless the coach is on in Guided mode. */
export function useAskCoachAboutTerm(): AskCoachAboutTerm | null {
  const queryClient = useQueryClient();
  const enabled = useCoachEnabled();
  const { pathname } = useLocation();
  return useMemo(
    () =>
      enabled
        ? (termId, term) =>
            void explainTerm(queryClient, termId, term, coachContext(queryClient, pathname))
        : null,
    [enabled, queryClient, pathname],
  );
}

/**
 * For an answer that costs money: asked for once per key in this run of the app, then only by an
 * explicit `refetch`. Never by focus, remount, reconnect, an invalidation (`static`) or an
 * automatic retry. `static` only protects an answer: after a failure, `askOnce` keeps it off.
 */
const PAID_QUERY = {
  staleTime: "static",
  gcTime: Infinity,
  retry: false,
  retryOnMount: false,
  refetchOnMount: false,
  refetchOnWindowFocus: false,
  refetchOnReconnect: false,
  networkMode: "always",
} as const;

const askOnce = (ask: boolean) => (q: { state: { status: string } }) =>
  ask && q.state.status !== "error";

/** Reads the spend meter again, however the request ended. */
async function paid<T>(queryClient: QueryClient, answer: Promise<T>): Promise<T> {
  try {
    return await answer;
  } finally {
    refreshCoachStatus(queryClient);
  }
}

/** The coach's note on a Guided trade (UI_SPEC §10.6 step 5): one request per plan id. */
export function usePretradeReview(planId: string, ask: boolean) {
  const queryClient = useQueryClient();
  return useQuery({
    queryKey: ["coach", "pretrade", planId],
    queryFn: () => paid(queryClient, coachPretradeReview(planId)),
    ...PAID_QUERY,
    enabled: askOnce(ask),
  });
}

export const coachPlanDraftKey = ["coach", "plan-draft"] as const;

/** The coach's plan to start from (UI_SPEC §10.2 step 3), until the About you answers change. */
export function useCoachPlanDraft(ask: boolean) {
  const queryClient = useQueryClient();
  return useQuery({
    queryKey: coachPlanDraftKey,
    queryFn: () => paid(queryClient, coachPlanDraft()),
    ...PAID_QUERY,
    enabled: askOnce(ask),
  });
}

/**
 * The company card's summary. It is about the company only, so it is the same for every account
 * and kind of money. Opening the page asks for it once per company in this run of the app;
 * Rust answers again for free the same New York day.
 * After that only "Refresh" or "Try again" asks (`PAID_QUERY`).
 */
export function useCompanySummary(instrumentId: string, enabled: boolean) {
  const queryClient = useQueryClient();
  const queryKey = ["coach", "company", instrumentId] as const;
  const query = useQuery<CoachAnswer>({
    queryKey,
    queryFn: () => paid(queryClient, coachCompanySummary(instrumentId)),
    ...PAID_QUERY,
    enabled: askOnce(enabled),
  });
  const refreshKey = ["coach", "company-refresh", instrumentId];
  const refresh = useMutation({
    mutationKey: refreshKey,
    mutationFn: () => coachCompanySummary(instrumentId, true),
    onSuccess: (answer) => queryClient.setQueryData(queryKey, answer),
    onSettled: () => refreshCoachStatus(queryClient),
    networkMode: "always",
  });
  // Also true after leaving the page and coming back while it runs.
  const refreshing = useIsMutating({ mutationKey: refreshKey }) > 0;
  return { query, refresh, refreshing };
}
