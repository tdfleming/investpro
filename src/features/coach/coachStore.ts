// The coach dock's conversation (docs/UI_SPEC.md §10.9), Today's brief (§10.3) and the
// Journal's monthly review (§10.8), in memory only. Events go to one or the other by their `route`, never to both. Rust keeps its own
// copy and clears it on a mode, money, account or session change and on opt-out;
// `clearCoachConversation` is called at the same moments. After that, events and replies for
// the old requests match no turn and are dropped. Never holds the API key.
import { create } from "zustand";
import { coachCancel } from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type CoachAnswer,
  type CoachResponseEvent,
  type SessionState,
} from "../../lib/types";
import { COACH_COPY } from "./copy";

export type CoachPhase = "sending" | "streaming" | "done" | "refused" | "error" | "cancelled";

export type CoachTurn = {
  id: string;
  /** `term`: a `coach_explain_term` answer, which isn't streamed and can't be stopped. */
  kind: "ask" | "term" | "brief" | "review";
  termId?: string;
  /** `review`: the month it is about, "YYYY-MM". */
  month?: string;
  question: string;
  /** Known once the command has replied. */
  requestId: string | null;
  phase: CoachPhase;
  /** What has arrived so far: plain text, never parsed. */
  text: string;
  toolLabel: string | null;
  answer: CoachAnswer | null;
  error: AppError | null;
  /** Stop was pressed before the request id was known. */
  stopRequested: boolean;
  /** Events that arrived before `requestId` was known. */
  early: CoachResponseEvent[];
};

export type CoachTab = "coach" | "omni";
/** What the coach tab shows: the chat, or the alert box (UI_SPEC §10.9). */
export type CoachTask = "ask" | "alert";

type CoachStore = {
  tab: CoachTab;
  task: CoachTask;
  conversationId: string | null;
  /** The chat; a `brief` is never in here. */
  turns: CoachTurn[];
  /** The last `coach_daily_brief` asked for. */
  brief: CoachTurn | null;
  /** The last `coach_monthly_review` asked for. */
  review: CoachTurn | null;
  /** Bumped to move focus to the question box (and show the chat). */
  focusSeq: number;
  selectTab: (tab: CoachTab) => void;
  selectTask: (task: CoachTask) => void;
  focusComposer: () => void;
  begin: (turn: Pick<CoachTurn, "kind" | "question" | "termId" | "month">) => string;
  /** The command replied. False when its turn is gone (cleared meanwhile). */
  attach: (turnId: string, started: { requestId: string; conversationId?: string }) => boolean;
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

const EMPTY = { conversationId: null, turns: [], brief: null, review: null };

/** The turn with this id, in the chat, the brief or the review. */
export function findTurn(id: string): CoachTurn | undefined {
  const { turns, brief, review } = useCoachStore.getState();
  if (brief?.id === id) return brief;
  if (review?.id === id) return review;
  return turns.find((t) => t.id === id);
}

/** Runs `change` on the turns that events of this route are for. */
function changeRoute(
  s: CoachStore,
  route: CoachResponseEvent["route"],
  change: (t: CoachTurn) => CoachTurn,
): Partial<CoachStore> {
  if (route === "ask") return { turns: s.turns.map(change) };
  if (route === "daily_brief" && s.brief) return { brief: change(s.brief) };
  if (route === "monthly_review" && s.review) return { review: change(s.review) };
  return {};
}

/** The turn an event belongs to. */
export function turnForEvent(e: CoachResponseEvent): CoachTurn | undefined {
  const { turns, brief, review } = useCoachStore.getState();
  if (e.route === "daily_brief") return brief?.requestId === e.requestId ? brief : undefined;
  if (e.route === "monthly_review") return review?.requestId === e.requestId ? review : undefined;
  return e.route === "ask" ? turns.find((t) => t.requestId === e.requestId) : undefined;
}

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
      early: [],
    };
    set((s) =>
      turn.kind === "brief"
        ? { brief: next }
        : turn.kind === "review"
          ? { review: next }
          : { turns: [...s.turns, next] },
    );
    return id;
  },
  attach: (turnId, started) => {
    const turn = findTurn(turnId);
    if (!turn) return false;
    const { requestId, conversationId } = started;
    if (conversationId !== undefined) set({ conversationId });
    get().patch(
      turnId,
      turn.early
        .filter((e) => e.requestId === requestId)
        .reduce(applyEvent, { ...turn, requestId, early: [] }),
    );
    return true;
  },
  receive: (event) =>
    set((s) =>
      changeRoute(s, event.route, (t) => {
        if (t.requestId === event.requestId) return applyEvent(t, event);
        // Its command hasn't replied yet, so this may be its event.
        const waiting = t.kind !== "term" && t.requestId === null && isRunning(t);
        return waiting ? { ...t, early: [...t.early, event] } : t;
      }),
    ),
  patch: (turnId, patch) =>
    set((s) =>
      s.brief?.id === turnId
        ? { brief: { ...s.brief, ...patch } }
        : s.review?.id === turnId
          ? { review: { ...s.review, ...patch } }
          : { turns: s.turns.map((t) => (t.id === turnId ? { ...t, ...patch } : t)) },
    ),
  forgetConversationId: () => set({ conversationId: null }),
  clearConversation: () => set({ ...EMPTY }),
}));

const onCleared = new Set<() => void>();

/** Runs `clear` whenever the coach's memory is cleared (suggestions outside the chat). */
export function onCoachCleared(clear: () => void): void {
  onCleared.add(clear);
}

/**
 * Account, session, mode or money change, opt-out, key removal: nothing carries over, the brief
 * and the monthly review included (one account's holdings, one kind of money's journal). Stops
 * what is running first: without its turn there is no Stop button, and an answer nobody can
 * see must not run on. (A question still being sent is stopped by `askCoach` once its request
 * id is known.)
 */
export function clearCoachConversation(): void {
  const { turns, brief, review, clearConversation } = useCoachStore.getState();
  for (const t of [...turns, brief, review]) {
    if (t === null) continue;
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
