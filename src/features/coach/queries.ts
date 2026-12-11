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
  coachExplainTerm,
  coachGetSettings,
  coachStatus,
  coachUpdateSettings,
} from "../../lib/ipc";
import {
  toAppError,
  type CoachAnswer,
  type CoachScreenContext,
  type CoachSettingsPatch,
  type CoachStatus,
} from "../../lib/types";
import { useOmniStore } from "../omni/omniStore";
import { useSelectedAccountId } from "../orders/useOrderData";
import { useMode, useModeStore } from "../shell/modeStore";
import { clearCoachConversation, isRunning, useCoachStore, type CoachTurn } from "./coachStore";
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

const findTurn = (id: string): CoachTurn | undefined =>
  useCoachStore.getState().turns.find((t) => t.id === id);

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
  else announce(turnProblem(turn) ?? COACH_COPY.answered);
}

/**
 * Mount once (in the Shell): `coach-response` events update their turn, a final one refreshes
 * the spend meter, and a mode or money change clears the conversation (Rust does too).
 */
export function useCoachResponses(): void {
  const queryClient = useQueryClient();
  useTauriEvent("coach-response", (event) => {
    const byRequest = () =>
      useCoachStore.getState().turns.find((t) => t.requestId === event.requestId);
    const before = byRequest();
    useCoachStore.getState().receive(event);
    if (event.status === "streaming" || event.status === "tool") return;
    refreshCoachStatus(queryClient);
    if (before && isRunning(before)) announceEnd(byRequest());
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
  } catch (e) {
    const error = toAppError(e);
    if (!findTurn(id)) return;
    useCoachStore
      .getState()
      .patch(
        id,
        error.kind === "cancelled_by_user" ? { phase: "cancelled" } : { phase: "error", error },
      );
    // Rust may have dropped this conversation: the next question starts a new one.
    if (error.kind === "validation") useCoachStore.getState().forgetConversationId();
    announceEnd(findTurn(id));
    refreshCoachStatus(queryClient);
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

/** "Ask the coach about this" on a glossary term: the answer shows in the coach dock. */
export async function explainTerm(
  queryClient: QueryClient,
  termId: string,
  term: string,
  context: CoachScreenContext,
): Promise<void> {
  if (useOmniStore.getState().view === "consent") useOmniStore.getState().showChat();
  useOmniStore.getState().setOpen(true);
  const store = useCoachStore.getState();
  store.selectTab("coach");
  store.focusComposer();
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
 * The company card's summary. Opening the page asks for it once per company, account and
 * kind of money in this run of the app; Rust answers again for free the same New York day.
 * After that only "Refresh" or "Try again" asks: never focus, remount, reconnect, an
 * invalidation (`static`) or an automatic retry, because each uncached answer costs money.
 */
export function useCompanySummary(instrumentId: string, enabled: boolean) {
  const queryClient = useQueryClient();
  const accountId = useSelectedAccountId();
  const money = useModeStore((s) => s.state?.money);
  const queryKey = ["coach", "company", accountId, money, instrumentId] as const;
  const query = useQuery<CoachAnswer>({
    queryKey,
    queryFn: async () => {
      try {
        return await coachCompanySummary(instrumentId);
      } finally {
        refreshCoachStatus(queryClient);
      }
    },
    // `static` only protects an answer: after a failure, off until "Try again" (`refetch`).
    enabled: (q) => enabled && q.state.status !== "error",
    staleTime: "static",
    gcTime: Infinity,
    retry: false,
    retryOnMount: false,
    refetchOnMount: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    networkMode: "always",
  });
  const refreshKey = ["coach", "company-refresh", ...queryKey.slice(2)];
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
