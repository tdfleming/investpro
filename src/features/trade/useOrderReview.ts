// The one path in Guided mode that previews and sends orders (Trade step 6, Holdings →
// "Rebalance review"), and only through the gated commands (CLAUDE.md rule 4): real money
// uses `preview_batch` / `submit_batch`, practice `paper_preview` / `paper_submit`. Rust
// raises the N-5 acknowledgment and the native confirm dialogs, enforces the N-6 cool-off on
// its own clock and writes the journal entries. The UI never retries a send (rule 5): after
// any error that may have left the app, the preview is dropped and only a new one can be sent.
import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { paperKeys, planHealthKey, useTauriEvent } from "../../lib/events";
import { paperPreview, paperSubmit, previewBatch, submitBatch } from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type AppErrorKind,
  type Money,
  type OrderDraft,
  type PaperSubmitResult,
  type PreviewResult,
  type SubmitResult,
} from "../../lib/types";
import { msUntilExpiry, useLiveTrading } from "../orders/BatchPreview";
import { TRADE_COPY } from "./copy";
import { journalKeyRoot } from "./queries";

/** Errors after which nothing can have been sent: the same preview may be sent again. */
const NOTHING_SENT: readonly AppErrorKind[] = [
  "cancelled_by_user",
  "blocked",
  "validation",
  "not_connected",
];

export type Outcome =
  { kind: "real"; result: SubmitResult } | { kind: "paper"; result: PaperSubmitResult };

/** How a send goes on. `uncertain`: an error after which the orders may have been sent. */
export type SendState =
  | { state: "sending" }
  /** `error`: why, unless the user pressed the safe button. */
  | { state: "not_sent"; error?: AppError }
  | { state: "sent"; outcome: Outcome; preview: PreviewResult }
  | { state: "uncertain"; error: AppError };

/** Seconds left until `until` (RFC 3339), rounded up; 0 when past or missing. */
export function secondsUntil(until: string | undefined, now: number): number {
  if (!until) return 0;
  const at = Date.parse(until);
  if (Number.isNaN(at)) return 0;
  return Math.max(0, Math.ceil((at - now) / 1000));
}

/** Drops a leading minus: the label ("cost"/"proceeds") already says which way. */
export function unsigned(value: string): string {
  return value.replace(/^\s*[-−]/, "");
}

/** One result line per order. `id` is the preview entry's `clientOrderId`. */
export type OutcomeLine = {
  id: string;
  symbol?: string;
  text: string;
  tone: "info" | "loss" | "live";
};

export function outcomeLines(outcome: Outcome): OutcomeLine[] {
  if (outcome.kind === "real") {
    const r = outcome.result;
    return [
      ...r.accepted.map((x): OutcomeLine => ({
        id: x.clientOrderId,
        text: TRADE_COPY.sent,
        tone: "info",
      })),
      ...r.rejected.map((x): OutcomeLine => ({
        id: x.clientOrderId,
        text: TRADE_COPY.rejected(x.message),
        tone: "loss",
      })),
      ...r.unknown.map((x): OutcomeLine => ({
        id: x.clientOrderId,
        text: TRADE_COPY.unknown,
        tone: "live",
      })),
    ];
  }
  const r = outcome.result;
  return [
    ...r.filled.map((o): OutcomeLine => ({
      id: o.id,
      symbol: o.draft.symbol,
      text: TRADE_COPY.practiceFilled(o.filledPrice ?? ""),
      tone: "info",
    })),
    ...r.open.map((o): OutcomeLine => {
      const limit = o.limitPrice ?? o.draft.limitPrice;
      return {
        id: o.id,
        symbol: o.draft.symbol,
        text: limit ? TRADE_COPY.practicePlaced(limit) : TRADE_COPY.practicePlacedMarket,
        tone: "info",
      };
    }),
    ...r.rejected.map((o): OutcomeLine => ({
      id: o.id,
      symbol: o.draft.symbol,
      text: TRADE_COPY.rejected(o.rejectReason ?? ""),
      tone: "loss",
    })),
  ];
}

export type OrderReview = {
  /** The current preview, or null while it is being fetched or after it failed. */
  preview: PreviewResult | null;
  previewError: AppError | null;
  /** 60 s passed, or Rust dropped the token. */
  expired: boolean;
  /** This preview was (or may have been) sent. */
  used: boolean;
  /** Seconds of the N-6 cool-off left. */
  remaining: number;
  /** Real money with live trading off. */
  liveBlocked: boolean;
  /** At least one order was accepted by the preview. */
  ready: boolean;
  canSend: boolean;
  sending: boolean;
  sendError: AppError | null;
  previewAgain: () => void;
  send: () => Promise<void>;
};

/**
 * Previews `drafts` once on mount (and again on `previewAgain`), then sends exactly that
 * preview's token. `drafts` must keep its identity while it doesn't change. `onSend` is also
 * called when the component is gone, so a result is never lost.
 */
export function useOrderReview({
  drafts,
  planId,
  money,
  onSend,
}: {
  drafts: OrderDraft[];
  planId: string;
  money: Money;
  onSend: (state: SendState) => void;
}): OrderReview {
  const practice = money === "practice";
  const queryClient = useQueryClient();
  const liveOn = useLiveTrading();
  const [seq, setSeq] = useState(0);
  const [preview, setPreview] = useState<{ seq: number; result: PreviewResult } | null>(null);
  const [previewError, setPreviewError] = useState<{ seq: number; error: AppError } | null>(null);
  const [expiredToken, setExpiredToken] = useState<string | null>(null);
  const [usedToken, setUsedToken] = useState<string | null>(null);
  const [sendError, setSendError] = useState<AppError | null>(null);
  const [sending, setSending] = useState(false);
  const sendingRef = useRef(false);
  const [now, setNow] = useState(() => Date.now());

  // Preview once (and again on "Preview again"). Sends nothing.
  useEffect(() => {
    let active = true;
    const run = practice ? paperPreview : previewBatch;
    run(drafts, planId).then(
      (result) => {
        if (!active) return;
        setNow(Date.now());
        setPreview({ seq, result });
      },
      (e: unknown) => {
        if (active) setPreviewError({ seq, error: toAppError(e) });
      },
    );
    return () => {
      active = false;
    };
  }, [drafts, planId, practice, seq]);

  const current = preview && preview.seq === seq ? preview.result : null;
  const token = current?.token;
  const expired = token !== undefined && expiredToken === token;
  const used = token !== undefined && usedToken === token;

  // 60 s token life (or Rust's expiresAt if sooner).
  useEffect(() => {
    if (!current) return;
    const t = setTimeout(() => setExpiredToken(current.token), msUntilExpiry(current.expiresAt));
    return () => clearTimeout(t);
  }, [current]);
  // Rust drops real tokens on account, session or mode changes (paper tokens silently).
  useTauriEvent("preview-invalidated", (p) => setExpiredToken(p.token));

  const remaining = secondsUntil(current?.guided?.coolOffUntil, now);
  useEffect(() => {
    if (remaining <= 0) return;
    const t = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(t);
  }, [remaining]);

  const ready = current !== null && current.readyCount > 0 && current.entries.some((e) => e.ok);
  const liveBlocked = !practice && !liveOn;
  const canSend = ready && !expired && !used && !liveBlocked && remaining === 0 && !sending;

  async function send() {
    if (!current || !canSend || sendingRef.current) return;
    sendingRef.current = true;
    setSending(true);
    setSendError(null);
    onSend({ state: "sending" });
    try {
      const outcome: Outcome = practice
        ? { kind: "paper", result: await paperSubmit(current.token) }
        : { kind: "real", result: await submitBatch(current.token) };
      setUsedToken(current.token);
      onSend({ state: "sent", outcome, preview: current });
    } catch (e) {
      const err = toAppError(e);
      const nothingSent = NOTHING_SENT.includes(err.kind);
      // Anything that may have left the app: never leave the same order one click away.
      if (!nothingSent) setUsedToken(current.token);
      // Safe button in Rust's dialog: nothing sent, the token stays valid, nothing to show.
      if (err.kind !== "cancelled_by_user") setSendError(err);
      const why = err.kind === "cancelled_by_user" ? {} : { error: err };
      onSend(nothingSent ? { state: "not_sent", ...why } : { state: "uncertain", error: err });
    } finally {
      sendingRef.current = false;
      setSending(false);
      // Rust may have written the journal entry or a paper order either way.
      void queryClient.invalidateQueries({ queryKey: journalKeyRoot });
      void queryClient.invalidateQueries({ queryKey: planHealthKey });
      if (practice) void queryClient.invalidateQueries({ queryKey: paperKeys.all });
    }
  }

  return {
    preview: current,
    previewError: previewError && previewError.seq === seq ? previewError.error : null,
    expired,
    used,
    remaining,
    liveBlocked,
    ready,
    canSend,
    sending,
    sendError,
    previewAgain: () => {
      // While a send is on its way its preview must stay the current one.
      if (sendingRef.current) return;
      setSendError(null);
      setSeq((s) => s + 1);
    },
    send,
  };
}
