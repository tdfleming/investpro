// Batch preview card (docs/UI_SPEC.md §5.4, SAFETY.md §4).
//
// Shows the drafts waiting in the batch, then ClearStreet's preview of them. "Submit"
// only hands Rust the preview token: Rust checks live trading and the token, raises the
// native confirmation dialog and sends exactly the stored orders (S-5). The UI never
// passes orders to submit, never retries, and disables Submit when the preview has
// expired (60 s or `preview-invalidated`) or live trading is off.

import { useEffect, useRef, useState } from "react";
import { Badge, Button, Callout, Card, EmptyState } from "../../components";
import { errorTone } from "../../lib/errors";
import { useTauriEvent } from "../../lib/events";
import { fmtClientId, fmtMoney } from "../../lib/format";
import { getLiveTrading, submitBatch } from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type AppErrorKind,
  type PreviewEntry,
  type SubmitResult,
} from "../../lib/types";
import { PREVIEW_TTL_MS, useTicketStore } from "./useTicketStore";

export const LIVE_OFF_TOOLTIP = "Turn on live trading to submit";
export const PREVIEW_EXPIRED = "Preview expired. Preview again.";
export const BATCH_CLEARED =
  "This batch was cleared so it can't be sent twice. Check the order list before placing it again.";

/** Errors after which the batch is kept (nothing can have been sent). */
const NOTHING_SENT: readonly AppErrorKind[] = [
  "cancelled_by_user",
  "blocked",
  "validation",
  "not_connected",
];

/**
 * Live trading state for the Submit button: `get_live_trading` on mount, then every
 * `live-trading-changed` event (the same sources as the top-bar toggle, UI_SPEC §6.1).
 */
export function useLiveTrading(): boolean {
  const [on, setOn] = useState(false);
  const heardEvent = useRef(false);
  useEffect(() => {
    let active = true;
    getLiveTrading()
      .then((value) => {
        if (active && !heardEvent.current) setOn(value);
      })
      .catch(() => {
        if (active && !heardEvent.current) setOn(false);
      });
    return () => {
      active = false;
    };
  }, []);
  useTauriEvent("live-trading-changed", (payload) => {
    heardEvent.current = true;
    setOn(payload.on);
  });
  return on;
}

/** Milliseconds until the preview expires, capped at 60 s (clock skew can't extend it). */
export function msUntilExpiry(expiresAt: string, now: number = Date.now()): number {
  const at = new Date(expiresAt).getTime();
  if (Number.isNaN(at)) return PREVIEW_TTL_MS;
  return Math.max(0, Math.min(PREVIEW_TTL_MS, at - now));
}

/** Ticket labels (UI_SPEC §5.4) for `preview_batch` field-error keys. */
const FIELD_LABELS: Record<string, string> = {
  symbol: "Symbol",
  side: "Side",
  quantity: "Quantity",
  orderType: "Order type",
  limitPrice: "Limit price",
  stopPrice: "Stop price",
  trailingOffset: "Trailing offset",
  trailingOffsetType: "Trailing offset type",
  limitOffset: "Limit offset",
  timeInForce: "Time in force",
  expiresAt: "Expiry",
  strategy: "Strategy",
  dmaDestination: "Destination",
  strategyStartAt: "Start time",
  strategyEndAt: "End time",
  extendedHours: "Extended hours",
};

/** Label for a field-error key; unknown keys are shown as they are. */
export function fieldLabel(field: string): string {
  return FIELD_LABELS[field] ?? field;
}

/** Drops a leading minus: the label ("Cost"/"Proceeds") already says which way. */
function unsigned(value: string): string {
  return value.replace(/^\s*[-−]/, "");
}

function isBuy(summary: string): boolean {
  return /^BUY\b/.test(summary);
}

/** "Proceeds $… · BP after $…" (UI_SPEC §5.4); buys say "Cost". */
export function readyNote(entry: Extract<PreviewEntry, { ok: true }>): string {
  const label = isBuy(entry.summary) ? "Cost" : "Proceeds";
  return `${label} ${fmtMoney(unsigned(entry.netAmount))} · BP after ${fmtMoney(entry.buyingPowerAfter)}`;
}

function Summary({ children }: { children: string }) {
  // Order line in mono; `pre` keeps padded OSI symbols exact (CLAUDE.md rule 6).
  return (
    <span className="font-num text-[13px] whitespace-pre text-text tabular-nums">{children}</span>
  );
}

/** SAFETY.md §6: Omni-originated drafts carry a small "From Omni" badge. */
export const FROM_OMNI = "From Omni";

function FromOmniBadge() {
  return <Badge tone="info">{FROM_OMNI}</Badge>;
}

function PreviewRow({ entry, fromOmni }: { entry: PreviewEntry; fromOmni: boolean }) {
  return (
    <li className="flex items-start gap-3 py-2" data-testid="preview-row">
      {entry.ok ? <Badge tone="gain">READY</Badge> : <Badge tone="loss">REJECTED</Badge>}
      <div className="flex min-w-0 flex-col gap-0.5">
        <div className="flex flex-wrap items-center gap-2">
          <Summary>{entry.summary}</Summary>
          {fromOmni && <FromOmniBadge />}
        </div>
        {entry.ok ? (
          <>
            <span className="text-[12px] text-text-2">{readyNote(entry)}</span>
            {entry.errors.map((w, i) => (
              <span key={i} className="text-[12px] text-live">
                {w.type}: {w.description}
              </span>
            ))}
          </>
        ) : (
          <span className="text-[12px] text-loss-text">
            {entry.errorType}: {entry.errorMessage}
          </span>
        )}
      </div>
    </li>
  );
}

function SubmitOutcome({ result }: { result: SubmitResult }) {
  const accepted = result.accepted.length;
  return (
    <div className="flex flex-col gap-2" role="status" data-testid="submit-outcome">
      {accepted > 0 && (
        <Callout tone="info" title={`Sent ${accepted} order(s) to ClearStreet.`}>
          <span>Track them in the order list.</span>
        </Callout>
      )}
      {result.rejected.length > 0 && (
        <Callout tone="loss" title={`${result.rejected.length} order(s) rejected.`}>
          <ul className="flex flex-col gap-0.5">
            {result.rejected.map((r) => (
              <li key={r.clientOrderId}>
                <span className="font-num">{fmtClientId(r.clientOrderId)}</span> {r.errorType}:{" "}
                {r.message}
              </li>
            ))}
          </ul>
        </Callout>
      )}
      {result.unknown.length > 0 && (
        <Callout tone="live" title={`Outcome unknown for ${result.unknown.length} order(s).`}>
          <span>
            The submit timed out. The app is looking these up by client ID and never resubmits on
            its own. They show as UNKNOWN in the order list until found; check there before sending
            anything again.
          </span>
          <ul className="flex flex-col gap-0.5">
            {result.unknown.map((u) => (
              <li key={u.clientOrderId} className="font-num">
                {fmtClientId(u.clientOrderId)}
              </li>
            ))}
          </ul>
        </Callout>
      )}
      {result.requestId && (
        <span className="text-[12px] text-muted">
          Request ID: <span className="font-num select-all">{result.requestId}</span>
        </span>
      )}
    </div>
  );
}

export function BatchPreview() {
  const batch = useTicketStore((s) => s.batch);
  const preview = useTicketStore((s) => s.preview);
  const status = useTicketStore((s) => s.previewStatus);
  const hideRejected = useTicketStore((s) => s.hideRejected);
  const expirePreview = useTicketStore((s) => s.expirePreview);
  const markPreviewUsed = useTicketStore((s) => s.markPreviewUsed);
  const removeRejected = useTicketStore((s) => s.removeRejected);
  const removeFromBatch = useTicketStore((s) => s.removeFromBatch);
  const clearBatch = useTicketStore((s) => s.clearBatch);
  const draftErrors = useTicketStore((s) => s.draftErrors);
  const liveOn = useLiveTrading();

  const [submitting, setSubmitting] = useState(false);
  const submittingRef = useRef(false);
  // Tied to the preview token, so they disappear as soon as the batch changes.
  const [outcomeFor, setOutcome] = useState<{ token: string; result: SubmitResult } | null>(null);
  const [errorFor, setError] = useState<{ token: string; error: AppError } | null>(null);

  // 60 s expiry (or Rust's expiresAt if sooner).
  const token = preview?.token;
  const expiresAt = preview?.expiresAt;
  useEffect(() => {
    if (token === undefined || expiresAt === undefined || status !== "fresh") return;
    const t = setTimeout(() => expirePreview(token), msUntilExpiry(expiresAt));
    return () => clearTimeout(t);
  }, [token, expiresAt, status, expirePreview]);

  // Rust's own expiry / edit invalidation.
  useTauriEvent("preview-invalidated", (payload) => expirePreview(payload.token));

  const showPreview = preview !== null && status !== "used";
  const outcome = outcomeFor && outcomeFor.token === token ? outcomeFor.result : null;
  const error = errorFor && errorFor.token === token ? errorFor.error : null;
  const ready = preview?.readyCount ?? 0;
  const rejected = preview?.rejectedCount ?? 0;
  const entries = (preview?.entries ?? []).filter((e) => e.ok || !hideRejected);
  const expired = status === "expired";
  const omniDraftIds = new Set(
    batch.filter((b) => b.draft.source === "omni").map((b) => b.draft.draftId),
  );

  const submitDisabled = !showPreview || expired || !liveOn || ready === 0 || submitting;
  const submitReason = !showPreview
    ? undefined
    : !liveOn
      ? LIVE_OFF_TOOLTIP
      : expired
        ? PREVIEW_EXPIRED
        : undefined;

  async function onSubmit() {
    const { preview: p, previewStatus, previewOrigin: origin } = useTicketStore.getState();
    if (!p || previewStatus !== "fresh" || !liveOn || submittingRef.current) return;
    submittingRef.current = true;
    setSubmitting(true);
    setError(null);
    setOutcome(null);
    try {
      const result = await submitBatch(p.token);
      markPreviewUsed();
      // A "Send again…" preview holds none of the batch's drafts: keep the batch.
      if (origin === "batch") clearBatch();
      setOutcome({ token: p.token, result });
    } catch (e) {
      const err = toAppError(e);
      if (err.kind === "cancelled_by_user") {
        // Safe button: nothing sent, token stays valid until it expires (SAFETY.md §4.4).
        return;
      }
      if (NOTHING_SENT.includes(err.kind)) {
        // e.g. live trading turned off, token expired: preview again.
        expirePreview(p.token);
        setError({ token: p.token, error: err });
      } else {
        // We can't be sure nothing went out: never leave the same batch one click away.
        markPreviewUsed();
        if (origin === "batch") {
          clearBatch();
          setError({
            token: p.token,
            error: { ...err, message: `${err.message} ${BATCH_CLEARED}` },
          });
        } else {
          setError({ token: p.token, error: err });
        }
      }
    } finally {
      submittingRef.current = false;
      setSubmitting(false);
    }
  }

  const title = showPreview
    ? `Batch preview · ${ready} ready, ${rejected} rejected`
    : "Batch preview";

  return (
    <Card
      title={title}
      actions={
        showPreview ? (
          <>
            <Button
              variant="secondary"
              size="sm"
              disabled={rejected === 0 || hideRejected}
              onClick={removeRejected}
            >
              Remove rejected
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={submitDisabled}
              title={submitReason}
              aria-describedby={submitReason ? "submit-reason" : undefined}
              onClick={() => void onSubmit()}
            >
              Submit {ready} {ready === 1 ? "order" : "orders"}…
            </Button>
          </>
        ) : undefined
      }
    >
      <div className="flex flex-col gap-3">
        {submitReason && (
          <p
            id="submit-reason"
            role="status"
            className={expired ? "text-[13px] font-medium text-live" : "text-[12px] text-muted"}
          >
            {expired ? PREVIEW_EXPIRED : submitReason}
          </p>
        )}

        {error && (
          <Callout tone={errorTone(error)} role="alert">
            <span>{error.message}</span>
            {error.requestId && (
              <span className="text-[12px]">
                Request ID: <span className="font-num select-all">{error.requestId}</span>
              </span>
            )}
          </Callout>
        )}

        {outcome && <SubmitOutcome result={outcome} />}

        {showPreview ? (
          <ul aria-label="Preview" className="flex flex-col divide-y divide-line-soft">
            {entries.map((e) => (
              <PreviewRow key={e.clientOrderId} entry={e} fromOmni={omniDraftIds.has(e.draftId)} />
            ))}
          </ul>
        ) : batch.length > 0 ? (
          <ul aria-label="Batch" className="flex flex-col divide-y divide-line-soft">
            {batch.map((item) => {
              const lines =
                item.planned.length > 0 ? item.planned.map((p) => p.summary) : [item.draft.symbol];
              return (
                <li
                  key={item.draft.draftId}
                  className="flex items-center justify-between gap-3 py-2"
                  data-testid="batch-row"
                >
                  <div className="flex min-w-0 flex-col gap-0.5">
                    {item.draft.source === "omni" && (
                      <span className="self-start">
                        <FromOmniBadge />
                      </span>
                    )}
                    {lines.map((line, i) => (
                      <Summary key={i}>{line}</Summary>
                    ))}
                    {Object.entries(draftErrors[item.draft.draftId] ?? {}).map(([field, msg]) => (
                      <span
                        key={field}
                        className="text-[12px] text-loss-text"
                        data-testid="batch-row-error"
                      >
                        {fieldLabel(field)}: {msg}
                      </span>
                    ))}
                  </div>
                  <Button
                    variant="ghost"
                    size="sm"
                    aria-label={`Remove ${lines.join(" and ")} from batch`}
                    onClick={() => removeFromBatch(item.draft.draftId)}
                  >
                    Remove
                  </Button>
                </li>
              );
            })}
          </ul>
        ) : (
          !outcome && <EmptyState text="Add orders to the batch, then preview them." />
        )}
      </div>
    </Card>
  );
}
