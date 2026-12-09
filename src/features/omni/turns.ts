// Live Omni turns (one user message + the response Rust is polling), kept in the TanStack
// Query cache under `omniTurnsKey` and updated from `omni-response` events (IPC.md).
// Pure functions so the event handling can be tested without React.

import type {
  AppError,
  OmniResponseEvent,
  OmniResponseStatus,
  ResponseContentPart,
} from "../../lib/types";

export type OmniTurn = {
  /** Stable React key: a local id until the first event or the send result arrives. */
  turnId: string;
  /** null until `omni_send` returns for a new thread. */
  threadId: string | null;
  /** The response being polled (follows `continuedInResponseId`); null while sending. */
  responseId: string | null;
  userText: string;
  status: OmniResponseStatus | "sending";
  parts: ResponseContentPart[];
  /** `final` from the event: stop the spinner. */
  final: boolean;
  /** Steered/merged: the poller continues in this response. */
  continuedIn?: string;
  /** `execution_interrupted`, or `failed` with no error detail. */
  interrupted: boolean;
  /** Any other error Rust attached (`failed`, or a give-up while steered/running). */
  errorMessage?: string;
  /** `omni_send` itself was rejected (nothing is being polled). */
  sendError?: AppError;
};

export const OMNI_INTERRUPTED = "Omni was interrupted. Send your message again.";

let localSeq = 0;

/** A turn shown as soon as the user presses Send (before `omni_send` returns). */
export function pendingTurn(text: string, threadId: string | null): OmniTurn {
  localSeq += 1;
  return {
    turnId: `local-${localSeq}`,
    threadId,
    responseId: null,
    userText: text,
    status: "sending",
    parts: [],
    final: false,
    interrupted: false,
  };
}

function eventFields(ev: OmniResponseEvent): Partial<OmniTurn> {
  const failed = ev.status === "failed";
  const code = ev.error?.code;
  // Rust may end a steered/merged response with an error (hop limit, time limit), so the
  // message is shown whatever the status; only a bare `failed` falls back to "interrupted".
  const interrupted = code === "execution_interrupted" || (failed && code === undefined);
  return {
    threadId: ev.threadId,
    responseId: ev.responseId,
    status: ev.status,
    // A continuation may start with no parts yet: keep what is on screen until it has some.
    final: ev.final,
    continuedIn: ev.continuedInResponseId,
    interrupted,
    errorMessage: !interrupted ? ev.error?.message : undefined,
  };
}

/** Applies one `omni-response` event. Returns a new array (never mutates). */
export function applyOmniResponse(turns: readonly OmniTurn[], ev: OmniResponseEvent): OmniTurn[] {
  const i = turns.findIndex(
    (t) => t.responseId === ev.responseId || t.continuedIn === ev.responseId,
  );
  if (i === -1) {
    // The event beat the `omni_send` result: start the turn; attachSend merges the text.
    return [
      ...turns,
      {
        turnId: ev.responseId,
        userText: "",
        parts: ev.parts,
        threadId: ev.threadId,
        responseId: ev.responseId,
        status: ev.status,
        final: ev.final,
        interrupted: false,
        ...eventFields(ev),
      },
    ];
  }
  const t = turns[i];
  const isContinuation = t.responseId !== ev.responseId;
  const parts = isContinuation && ev.parts.length === 0 ? t.parts : ev.parts;
  const next = turns.slice();
  next[i] = { ...t, ...eventFields(ev), parts };
  return next;
}

/** `omni_send` returned: give the local turn its thread and response ids. */
export function attachSend(
  turns: readonly OmniTurn[],
  turnId: string,
  sent: { threadId: string; responseId: string },
): OmniTurn[] {
  const local = turns.find((t) => t.turnId === turnId);
  if (!local) return turns.slice();
  const early = turns.find((t) => t.turnId !== turnId && t.responseId === sent.responseId);
  if (early) {
    // Events already arrived for this response: keep them and add the user's text.
    return turns
      .filter((t) => t.turnId !== turnId)
      .map((t) => (t === early ? { ...t, userText: local.userText } : t));
  }
  return turns.map((t) =>
    t.turnId === turnId
      ? { ...t, threadId: sent.threadId, responseId: sent.responseId, status: "queued" }
      : t,
  );
}

/** `omni_send` was rejected. */
export function failSend(turns: readonly OmniTurn[], turnId: string, error: AppError): OmniTurn[] {
  return turns.map((t) =>
    t.turnId === turnId ? { ...t, final: true, status: "failed", sendError: error } : t,
  );
}

/** Still waiting for Omni (three-dot indicator, Send disabled). */
export function isPolling(turn: OmniTurn): boolean {
  return !turn.final && turn.sendError === undefined;
}
