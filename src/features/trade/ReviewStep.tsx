// UI_SPEC §10.6 step 6, "Review and confirm", and the results. The only place in Guided
// mode that can send an order, and only through the gated commands (CLAUDE.md rule 4):
// real money previews with `preview_batch([plan.draft], planId)` and sends the token with
// `submit_batch`; practice uses `paper_preview` / `paper_submit`. Rust raises the N-5
// acknowledgment and the native confirm dialogs, enforces the N-6 cool-off on its own clock
// and writes the journal entry. The UI never retries a send (rule 5): after any error that
// may have left the app, the preview is dropped and only a new preview can be sent.
import { useEffect, useId, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Button, Callout, PracticeBadge } from "../../components";
import { paperKeys, planHealthKey, useTauriEvent } from "../../lib/events";
import { journalAdd, paperPreview, paperSubmit, previewBatch, submitBatch } from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type AppErrorKind,
  type GuidedOrderPlan,
  type Money,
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

type Outcome =
  { kind: "real"; result: SubmitResult } | { kind: "paper"; result: PaperSubmitResult };

/** Seconds left until `until` (RFC 3339), rounded up; 0 when past or missing. */
export function secondsUntil(until: string | undefined, now: number): number {
  if (!until) return 0;
  const at = Date.parse(until);
  if (Number.isNaN(at)) return 0;
  return Math.max(0, Math.ceil((at - now) / 1000));
}

/** Drops a leading minus: the label ("cost"/"proceeds") already says which way. */
function unsigned(value: string): string {
  return value.replace(/^\s*[-−]/, "");
}

export function ReviewStep({
  plan,
  name,
  instrumentId,
  money,
  onFinished,
}: {
  plan: GuidedOrderPlan;
  name: string;
  instrumentId: string;
  money: Money;
  onFinished: () => void;
}) {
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
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const [now, setNow] = useState(() => Date.now());

  // Preview once per plan (and again on "Preview again"). Sends nothing.
  useEffect(() => {
    let active = true;
    const run = practice ? paperPreview : previewBatch;
    run([plan.draft], plan.planId).then(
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
  }, [plan, practice, seq]);

  const current = preview && preview.seq === seq ? preview.result : null;
  const currentError = previewError && previewError.seq === seq ? previewError.error : null;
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

  const coolOffUntil = current?.guided?.coolOffUntil;
  const remaining = secondsUntil(coolOffUntil, now);
  useEffect(() => {
    if (remaining <= 0) return;
    const t = setInterval(() => setNow(Date.now()), 250);
    return () => clearInterval(t);
  }, [remaining]);

  function previewAgain() {
    setSendError(null);
    setSeq((s) => s + 1);
  }

  const entry = current?.entries[0];
  const ready = current !== null && current.readyCount > 0 && entry?.ok === true;
  const liveBlocked = !practice && !liveOn;
  const canSend = ready && !expired && !used && !liveBlocked && remaining === 0 && !sending;

  async function send() {
    if (!current || !canSend || sendingRef.current) return;
    sendingRef.current = true;
    setSending(true);
    setSendError(null);
    try {
      const result: Outcome = practice
        ? { kind: "paper", result: await paperSubmit(current.token) }
        : { kind: "real", result: await submitBatch(current.token) };
      setUsedToken(current.token);
      setOutcome(result);
      onFinished();
    } catch (e) {
      const err = toAppError(e);
      // Safe button in Rust's dialog: nothing sent, the token stays valid.
      if (err.kind === "cancelled_by_user") return;
      // Anything that may have left the app: never leave the same order one click away.
      if (!NOTHING_SENT.includes(err.kind)) setUsedToken(current.token);
      setSendError(err);
    } finally {
      sendingRef.current = false;
      setSending(false);
      // Rust may have written the journal entry or a paper order either way.
      void queryClient.invalidateQueries({ queryKey: journalKeyRoot });
      void queryClient.invalidateQueries({ queryKey: planHealthKey });
      if (practice) void queryClient.invalidateQueries({ queryKey: paperKeys.all });
    }
  }

  if (outcome) {
    return <Results outcome={outcome} money={money} instrumentId={instrumentId} />;
  }

  const market = plan.draft.orderType === "MARKET";
  const limit = plan.draft.limitPrice ?? plan.limitPrice;
  const estimate = entry?.ok ? unsigned(entry.netAmount) : plan.estimatedAmount;
  const announced = remaining > 0 ? TRADE_COPY.sendIn(Math.ceil(remaining / 10) * 10) : "";

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-1.5 rounded-md border border-line bg-s1 p-4">
        <p className="text-[16px] font-semibold text-text">
          {market
            ? TRADE_COPY.reviewLineMarket(plan.draft.side, plan.draft.quantity, name)
            : TRADE_COPY.reviewLine(plan.draft.side, plan.draft.quantity, name, limit)}
        </p>
        <p className="font-num text-[14px] text-text-2 tabular-nums">
          {TRADE_COPY.estimated(plan.draft.side, estimate)}
        </p>
        <p className="text-[12px] text-muted">
          {market ? TRADE_COPY.assumesMarket : TRADE_COPY.assumesLimit}
        </p>
        <p className="flex items-center gap-2 text-[13px] font-semibold text-text">
          {practice ? TRADE_COPY.practiceMoney : TRADE_COPY.realMoney}
          {practice && <PracticeBadge />}
        </p>
      </div>

      {current === null && currentError === null && (
        <p role="status" className="text-[13px] text-muted">
          {TRADE_COPY.previewing}
        </p>
      )}
      {currentError && (
        <Callout tone="loss" role="alert" title={currentError.message}>
          {currentError.requestId && <span>Request ID: {currentError.requestId}</span>}
        </Callout>
      )}
      {entry && !entry.ok && (
        <Callout tone="loss" role="alert" title={TRADE_COPY.rejected(entry.errorMessage)} />
      )}
      {current?.guided?.acknowledge && <Callout tone="live">{TRADE_COPY.ackNote}</Callout>}
      {current?.guided?.warnings.includes("day_trade_third") && (
        <Callout tone="live">{TRADE_COPY.dayTradeThird}</Callout>
      )}
      {liveBlocked && current && (
        <p role="status" className="text-[13px] font-medium text-live">
          {TRADE_COPY.liveOff}
        </p>
      )}
      {expired && !used && (
        <p role="status" className="text-[13px] font-medium text-live">
          {TRADE_COPY.previewExpired}
        </p>
      )}
      {sendError && (
        <Callout tone={sendError.kind === "outcome_unknown" ? "live" : "loss"} role="alert">
          <span>{sendError.message}</span>
          {sendError.kind === "outcome_unknown" && <span>{TRADE_COPY.unknown}</span>}
          {sendError.requestId && <span>Request ID: {sendError.requestId}</span>}
        </Callout>
      )}

      <p aria-live="polite" className="sr-only">
        {announced}
      </p>
      <div className="flex flex-wrap items-center gap-3">
        <Button
          type="button"
          variant="primary"
          size="lg"
          disabled={!canSend}
          onClick={() => void send()}
        >
          {remaining > 0 && ready && !expired ? TRADE_COPY.sendIn(remaining) : TRADE_COPY.send}
        </Button>
        {(expired || used || currentError || (sendError && !used)) && (
          <Button type="button" variant="secondary" onClick={previewAgain}>
            {TRADE_COPY.previewAgain}
          </Button>
        )}
      </div>
    </div>
  );
}

function Results({
  outcome,
  money,
  instrumentId,
}: {
  outcome: Outcome;
  money: Money;
  instrumentId: string;
}) {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const id = useId();
  const [note, setNote] = useState("");
  const [noteError, setNoteError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [saving, setSaving] = useState(false);

  const lines: { text: string; tone: "info" | "loss" | "live" }[] = [];
  if (outcome.kind === "real") {
    const r = outcome.result;
    if (r.accepted.length > 0) lines.push({ text: TRADE_COPY.sent, tone: "info" });
    for (const x of r.rejected) lines.push({ text: TRADE_COPY.rejected(x.message), tone: "loss" });
    if (r.unknown.length > 0) lines.push({ text: TRADE_COPY.unknown, tone: "live" });
  } else {
    const r = outcome.result;
    for (const o of r.filled) {
      lines.push({ text: TRADE_COPY.practiceFilled(o.filledPrice ?? ""), tone: "info" });
    }
    for (const o of r.open) {
      const limit = o.limitPrice ?? o.draft.limitPrice;
      lines.push({
        text: limit ? TRADE_COPY.practicePlaced(limit) : TRADE_COPY.practicePlacedMarket,
        tone: "info",
      });
    }
    for (const o of r.rejected) {
      lines.push({ text: TRADE_COPY.rejected(o.rejectReason ?? ""), tone: "loss" });
    }
  }

  async function saveNote() {
    setNoteError(null);
    setSaving(true);
    try {
      await journalAdd({ money, instrumentId, note });
      setSaved(true);
      void queryClient.invalidateQueries({ queryKey: journalKeyRoot });
    } catch (e) {
      const err = toAppError(e);
      setNoteError(err.details?.note ?? err.message);
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="flex flex-col gap-4" data-testid="trade-results">
      <div role="status" className="flex flex-col gap-2">
        {money === "practice" && <PracticeBadge className="self-start" />}
        {lines.map((l, i) => (
          <Callout key={i} tone={l.tone} title={l.text} />
        ))}
      </div>
      {saved ? (
        <p role="status" className="text-[13px] text-text-2">
          {TRADE_COPY.noteSaved}
        </p>
      ) : (
        <div className="flex flex-col gap-2">
          <label htmlFor={`${id}-note`} className="text-[12px] font-semibold text-muted">
            {TRADE_COPY.addNote}
          </label>
          <textarea
            id={`${id}-note`}
            rows={3}
            value={note}
            onChange={(e) => setNote(e.target.value)}
            aria-invalid={noteError ? true : undefined}
            aria-describedby={noteError ? `${id}-note-error` : undefined}
            className="w-full resize-y rounded-sm border border-line bg-bg px-3 py-2 text-[14px] leading-6 text-text hover:border-muted aria-[invalid=true]:border-loss"
          />
          {noteError && (
            <p id={`${id}-note-error`} className="text-[12px] font-medium text-loss-text">
              {noteError}
            </p>
          )}
          <div>
            <Button
              type="button"
              variant="secondary"
              disabled={saving || note.trim() === ""}
              onClick={() => void saveNote()}
            >
              {TRADE_COPY.saveNote}
            </Button>
          </div>
        </div>
      )}
      <div>
        <Button type="button" variant="primary" onClick={() => navigate("/today")}>
          {TRADE_COPY.done}
        </Button>
      </div>
    </div>
  );
}
