// What every Guided order review shows around its orders (UI_SPEC §10.6 step 6): preview
// state, warnings, errors, the cool-off countdown, and the Send / "Preview again" buttons.
import type { ReactNode } from "react";
import { Button, Callout } from "../../components";
import { TRADE_COPY } from "./copy";
import type { OrderReview } from "./useOrderReview";

export function ReviewControls({
  review,
  sendLabel,
  uncertainNote,
  children,
}: {
  review: OrderReview;
  sendLabel: string;
  /** Extra line after an error that may have sent something. */
  uncertainNote?: string;
  /** Shown after the preview state (e.g. the rejection of a single order). */
  children?: ReactNode;
}) {
  const { preview, previewError, sendError, expired, used, remaining } = review;
  const announced = remaining > 0 ? TRADE_COPY.sendIn(Math.ceil(remaining / 10) * 10) : "";
  return (
    <>
      {preview === null && previewError === null && (
        <p role="status" className="text-[13px] text-muted">
          {TRADE_COPY.previewing}
        </p>
      )}
      {previewError && (
        <Callout tone="loss" role="alert" title={previewError.message}>
          {previewError.requestId && <span>Request ID: {previewError.requestId}</span>}
        </Callout>
      )}
      {children}
      {preview?.guided?.acknowledge && <Callout tone="live">{TRADE_COPY.ackNote}</Callout>}
      {preview?.guided?.warnings.includes("day_trade_third") && (
        <Callout tone="live">{TRADE_COPY.dayTradeThird}</Callout>
      )}
      {review.liveBlocked && preview && (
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
          {used && uncertainNote && <span>{uncertainNote}</span>}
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
          disabled={!review.canSend}
          onClick={() => void review.send()}
        >
          {remaining > 0 && review.ready && !expired ? TRADE_COPY.sendIn(remaining) : sendLabel}
        </Button>
        {(expired || used || previewError || sendError) && (
          <Button
            type="button"
            variant="secondary"
            disabled={review.sending}
            onClick={review.previewAgain}
          >
            {TRADE_COPY.previewAgain}
          </Button>
        )}
      </div>
    </>
  );
}
