// The coach dock's conversation (docs/UI_SPEC.md §10.9), in memory only. Rust keeps its own
// copy and clears it on a mode, money, account or session change and on opt-out;
// `clearCoachConversation` is called at the same moments. After that, events and replies for
// the old requests match no turn and are dropped. Never holds the API key.
import { create } from "zustand";
import { coachCancel } from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type CoachAnswer,
  type CoachAskStarted,
  type CoachResponseEvent,
  type SessionState,
} from "../../lib/types";
import { COACH_COPY } from "./copy";

export type CoachPhase = "sending" | "streaming" | "done" | "refused" | "error" | "cancelled";

export type CoachTurn = {
  id: string;
  /** `term`: a `coach_explain_term` answer, which isn't streamed and can't be stopped. */
  kind: "ask" | "term";
  termId?: string;
  question: string;
  /** Known once `coach_ask` has replied. */
  requestId: string | null;
  phase: CoachPhase;
  /** What has arrived so far: plain text, never parsed. */
  text: string;
  toolLabel: string | null;
  answer: CoachAnswer | null;
  error: AppError | null;
  /** Stop was pressed before the request id was known. */
  stopRequested: boolean;
};

export type CoachTab = "coach" | "omni";
/** What the coach tab shows: the chat, or the alert box (UI_SPEC §10.9). */
export type CoachTask = "ask" | "alert";

type CoachStore = {
  tab: CoachTab;
  task: CoachTask;
  conversationId: string | null;
  turns: CoachTurn[];
  /** Events that arrived before `coach_ask` replied; at most one request waits at a time. */
  early: CoachResponseEvent[];
  /** Bumped to move focus to the question box (and show the chat). */
  focusSeq: number;
  selectTab: (tab: CoachTab) => void;
  selectTask: (task: CoachTask) => void;
  focusComposer: () => void;
  begin: (turn: Pick<CoachTurn, "kind" | "question" | "termId">) => string;
  /** `coach_ask` replied. False when its turn is gone (the conversation was cleared). */
  attach: (turnId: string, started: CoachAskStarted) => boolean;
  receive: (event: CoachResponseEvent) => void;
  patch: (turnId: string, patch: Partial<CoachTurn>) => void;
  forgetConversationId: () => void;
  clearConversation: () => void;
};

export const isRunning = (t: CoachTurn) => t.phase === "sending" || t.phase === "streaming";

const unavailable = (): AppError => ({ kind: "internal", message: COACH_COPY.unavailable });

/** Applies one event. A finished turn never changes again (one final event per request). */
export function applyEvent(turn: CoachTurn, e: CoachResponseEvent): CoachTurn {
  if (!isRunning(turn)) return turn;
  const text = turn.text + (e.textDelta ?? "");
  switch (e.status) {
    case "streaming":
      return { ...turn, phase: "streaming", text, toolLabel: null };
    case "tool":
      return { ...turn, phase: "streaming", text, toolLabel: e.toolLabel ?? null };
    case "done":
      return e.answer
        ? { ...turn, phase: "done", text: "", toolLabel: null, answer: e.answer }
        : { ...turn, phase: "error", text, toolLabel: null, error: unavailable() };
    case "refused":
      return { ...turn, phase: "refused", text: "", toolLabel: null };
    case "error":
      return {
        ...turn,
        phase: "error",
        text,
        toolLabel: null,
        error: e.error ? toAppError(e.error) : unavailable(),
      };
    case "cancelled":
      return { ...turn, phase: "cancelled", text, toolLabel: null };
  }
}

let lastId = 0;

const EMPTY = { conversationId: null, turns: [], early: [] };

export const useCoachStore = create<CoachStore>((set, get) => ({
  tab: "coach",
  task: "ask",
  ...EMPTY,
  focusSeq: 0,
  selectTab: (tab) => set({ tab }),
  selectTask: (task) => set({ task }),
  focusComposer: () => set((s) => ({ focusSeq: s.focusSeq + 1, task: "ask" })),
  begin: (turn) => {
    lastId += 1;
    const id = `turn-${lastId}`;
    const next: CoachTurn = {
      ...turn,
      id,
      requestId: null,
      phase: "sending",
      text: "",
      toolLabel: null,
      answer: null,
      error: null,
      stopRequested: false,
    };
    set((s) => ({
      turns: [...s.turns, next],
      early: turn.kind === "ask" ? [] : s.early,
    }));
    return id;
  },
  attach: (turnId, started) => {
    if (!get().turns.some((t) => t.id === turnId)) return false;
    set((s) => ({
      conversationId: started.conversationId,
      turns: s.turns.map((t) =>
        t.id === turnId
          ? s.early
              .filter((e) => e.requestId === started.requestId)
              .reduce(applyEvent, { ...t, requestId: started.requestId })
          : t,
      ),
      early: [],
    }));
    return true;
  },
  receive: (event) =>
    set((s) => {
      if (s.turns.some((t) => t.requestId === event.requestId)) {
        return {
          turns: s.turns.map((t) => (t.requestId === event.requestId ? applyEvent(t, event) : t)),
        };
      }
      const waiting = s.turns.some((t) => t.kind === "ask" && t.requestId === null && isRunning(t));
      return waiting ? { early: [...s.early, event] } : {};
    }),
  patch: (turnId, patch) =>
    set((s) => ({ turns: s.turns.map((t) => (t.id === turnId ? { ...t, ...patch } : t)) })),
  forgetConversationId: () => set({ conversationId: null }),
  clearConversation: () => set({ ...EMPTY }),
}));

const onCleared = new Set<() => void>();

/** Runs `clear` whenever the coach's memory is cleared (suggestions outside the chat). */
export function onCoachCleared(clear: () => void): void {
  onCleared.add(clear);
}

/**
 * Account, session, mode or money change, opt-out, key removal: nothing carries over. Stops
 * what is running first: without its turn there is no Stop button, and an answer nobody can
 * see must not run on. (A question still being sent is stopped by `askCoach` once its request
 * id is known.)
 */
export function clearCoachConversation(): void {
  const { turns, clearConversation } = useCoachStore.getState();
  for (const t of turns) {
    if (t.requestId !== null && isRunning(t)) {
      void coachCancel(t.requestId).catch(() => undefined);
    }
  }
  clearConversation();
  for (const clear of onCleared) clear();
}

/**
 * Clears only where Rust does (`Chats::observe_session`): not for the same account again,
 * since Rust keeps answering then. Call it before storing `next`.
 */
export function clearCoachOnSessionChange(prev: SessionState | null, next: SessionState): void {
  const same =
    prev?.state === "connected" &&
    next.state === "connected" &&
    prev.selectedAccountId === next.selectedAccountId;
  if (!same) clearCoachConversation();
}
