// Live Omni turns (one user message + the response Rust is polling), kept in the TanStack
// Query cache under `omniTurnsKey(accountId)` and updated from `omni-response` events
// (IPC.md). Pure functions so the event handling can be tested without React.
//
// Turn matching (steered / merged chains): a turn owns the response `omni_send` returned
// for it (`sentResponseId`). It follows `continuedInResponseId` only into a response that
// no other turn owns. When a newer turn's own response turns out to be the continuation of
// an older turn (the user steered a running answer), the older turn stops there and the
// newer turn takes its response, so a new answer never lands on an old turn and the
// user's text is never overwritten.

import type {
  AppError,
  OmniResponseEvent,
  OmniResponseStatus,
  ResponseContentPart,
} from "../../lib/types";

/** One `continuedInResponseId` hop a turn followed, with what it showed before. */
type Hop = {
  from: string | null;
  to: string;
  partsBefore: ResponseContentPart[];
  partsResponseIdBefore: string | null;
  statusBefore: OmniTurn["status"];
};

export type OmniTurn = {
  /** Stable React key: a local id until the first event or the send result arrives. */
  turnId: string;
  /** The account selected when the turn was sent (events for others are ignored). */
  accountId: number;
  /** null until `omni_send` returns for a new thread. */
  threadId: string | null;
  /** The response `omni_send` returned for this turn (or the event that started it). */
  sentResponseId: string | null;
  /** The response being polled (follows `continuedInResponseId`); null while sending. */
  responseId: string | null;
  /**
   * The response the shown `parts` came from. A continuation may start with no parts, so
   * this can lag `responseId`; structured actions must be converted with this id.
   */
  partsResponseId: string | null;
  userText: string;
  status: OmniResponseStatus | "sending";
  parts: ResponseContentPart[];
  /** `final` from the event: stop the spinner. */
  final: boolean;
  /** Steered/merged: the poller continues in this response. */
  continuedIn?: string;
  /** Continuations followed, oldest first. */
  hops: Hop[];
  /** `execution_interrupted`, or `failed` with no error detail. */
  interrupted: boolean;
  /** Any other error Rust attached (`failed`, or a give-up while steered/running). */
  errorMessage?: string;
  /** `omni_send` itself was rejected (nothing is being polled). */
  sendError?: AppError;
  /** The polled response's assistant message id, once reported (feedback target). */
  outputMessageId?: string;
};

export const OMNI_INTERRUPTED = "Omni was interrupted. Send your message again.";

let localSeq = 0;

/** A turn shown as soon as the user presses Send (before `omni_send` returns). */
export function pendingTurn(text: string, threadId: string | null, accountId: number): OmniTurn {
  localSeq += 1;
  return {
    turnId: `local-${localSeq}`,
    accountId,
    threadId,
    sentResponseId: null,
    responseId: null,
    partsResponseId: null,
    userText: text,
    status: "sending",
    parts: [],
    final: false,
    hops: [],
    interrupted: false,
  };
}

function statusFields(ev: OmniResponseEvent) {
  const failed = ev.status === "failed";
  const code = ev.error?.code;
  // Rust may end a steered/merged response with an error (hop limit, time limit), so the
  // message is shown whatever the status; only a bare `failed` falls back to "interrupted".
  const interrupted = code === "execution_interrupted" || (failed && code === undefined);
  return {
    status: ev.status,
    final: ev.final,
    continuedIn: ev.continuedInResponseId,
    interrupted,
    errorMessage: !interrupted ? ev.error?.message : undefined,
    outputMessageId: ev.outputMessageId,
  };
}

function eventParts(ev: OmniResponseEvent): ResponseContentPart[] {
  return Array.isArray(ev.parts) ? ev.parts : [];
}

/**
 * Applies one `omni-response` event for the selected account `accountId`. Events for any
 * other account are ignored (no turn is created). Returns a new array (never mutates).
 */
export function applyOmniResponse(
  turns: readonly OmniTurn[],
  ev: OmniResponseEvent,
  accountId: number | undefined,
): OmniTurn[] {
  if (accountId === undefined || ev.accountId !== accountId) return turns.slice();
  const mine = (t: OmniTurn) => t.accountId === accountId;
  let i = turns.findIndex((t) => mine(t) && t.sentResponseId === ev.responseId);
  if (i === -1) i = turns.findIndex((t) => mine(t) && t.responseId === ev.responseId);
  if (i === -1) i = turns.findIndex((t) => mine(t) && !t.final && t.continuedIn === ev.responseId);
  const parts = eventParts(ev);

  if (i === -1) {
    // The event beat the `omni_send` result: start the turn; attachSend merges the text.
    // Only while this dock has a send in flight for this account (the cache is reset on
    // every account switch and session change), so a response this dock didn't send in
    // the current account generation never becomes a turn.
    const orphans = turns.filter(
      (t) => mine(t) && t.userText === "" && t.turnId === t.sentResponseId,
    );
    const sending = turns.filter((t) => mine(t) && t.status === "sending");
    if (orphans.length >= sending.length) return turns.slice();
    return [
      ...turns,
      {
        turnId: ev.responseId,
        accountId,
        threadId: ev.threadId,
        sentResponseId: ev.responseId,
        responseId: ev.responseId,
        partsResponseId: ev.responseId,
        userText: "",
        parts,
        hops: [],
        ...statusFields(ev),
      },
    ];
  }

  const t = turns[i];
  const hops =
    t.responseId !== ev.responseId
      ? [
          ...t.hops,
          {
            from: t.responseId,
            to: ev.responseId,
            partsBefore: t.parts,
            partsResponseIdBefore: t.partsResponseId,
            statusBefore: t.status,
          },
        ]
      : t.hops;
  // A continuation may start with no parts yet: keep what is on screen (and the id it came
  // from) until it has some.
  const keepParts = parts.length === 0 && t.partsResponseId !== ev.responseId;
  let next: OmniTurn = {
    ...t,
    ...statusFields(ev),
    threadId: ev.threadId,
    responseId: ev.responseId,
    hops,
    parts: keepParts ? t.parts : parts,
    partsResponseId: keepParts ? t.partsResponseId : ev.responseId,
  };
  const target = ev.continuedInResponseId;
  if (
    target !== undefined &&
    turns.some((u, j) => j !== i && mine(u) && u.sentResponseId === target)
  ) {
    // The answer continues in a newer turn's own response: this turn ends here.
    next = { ...next, final: true, continuedIn: undefined };
  }
  const out = turns.slice();
  out[i] = next;
  return out;
}

/** `omni_send` returned: give the local turn its thread and response ids. */
export function attachSend(
  turns: readonly OmniTurn[],
  turnId: string,
  sent: { threadId: string; responseId: string },
): OmniTurn[] {
  const local = turns.find((t) => t.turnId === turnId);
  if (!local) return turns.slice();
  const R = sent.responseId;
  const others = (t: OmniTurn) => t.turnId !== turnId && t.accountId === local.accountId;

  // 1. Events already arrived for this response and started their own turn: keep them and
  //    add the user's text (never replacing text a turn already has).
  const early = turns.find((t) => others(t) && t.sentResponseId === R);
  if (early) {
    return turns
      .filter((t) => t.turnId !== turnId)
      .map((t) =>
        t === early ? { ...t, userText: t.userText === "" ? local.userText : t.userText } : t,
      );
  }

  // 2. An older turn followed (or is about to follow) this response as a continuation:
  //    the response is this turn's answer, so the older turn stops where it was.
  const follower = turns.find((t) => others(t) && (t.responseId === R || t.continuedIn === R));
  if (follower) {
    const k = follower.hops.findIndex((h) => h.to === R);
    let taken: OmniTurn;
    let stopped: OmniTurn;
    if (k === -1) {
      taken = {
        ...local,
        threadId: sent.threadId,
        sentResponseId: R,
        responseId: R,
        partsResponseId: null,
        status: "queued",
      };
      stopped = { ...follower, final: true, continuedIn: undefined };
    } else {
      const hop = follower.hops[k];
      const chain = new Set([R, ...follower.hops.slice(k + 1).map((h) => h.to)]);
      const ownParts = follower.partsResponseId !== null && chain.has(follower.partsResponseId);
      taken = {
        ...local,
        threadId: sent.threadId,
        sentResponseId: R,
        responseId: follower.responseId,
        partsResponseId: ownParts ? follower.partsResponseId : null,
        parts: ownParts ? follower.parts : [],
        status: follower.status,
        final: follower.final,
        continuedIn: follower.continuedIn,
        hops: follower.hops.slice(k + 1),
        interrupted: follower.interrupted,
        errorMessage: follower.errorMessage,
        outputMessageId: follower.outputMessageId,
      };
      stopped = {
        ...follower,
        responseId: hop.from,
        parts: hop.partsBefore,
        partsResponseId: hop.partsResponseIdBefore,
        status: hop.statusBefore,
        final: true,
        continuedIn: undefined,
        hops: follower.hops.slice(0, k),
        interrupted: false,
        errorMessage: undefined,
        outputMessageId: undefined,
      };
    }
    return turns.map((t) => (t === local ? taken : t === follower ? stopped : t));
  }

  return turns.map((t) =>
    t.turnId === turnId
      ? { ...t, threadId: sent.threadId, sentResponseId: R, responseId: R, status: "queued" }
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
