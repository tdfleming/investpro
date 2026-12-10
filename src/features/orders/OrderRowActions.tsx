// ACTIONS cells of the Open orders table (docs/UI_SPEC.md §5.4).
//
// Open orders: "Replace" (opens the ticket in Replace order mode) and "Cancel" (Rust raises
// the native "Cancel this order?" dialog; allowed with live trading off). Nothing here
// sends anything without a native dialog raised by Rust, and nothing is retried. UNKNOWN
// rows: "Check now" / "Dismiss" / "Send again…" (SAFETY.md §5).

import { useRef, useState } from "react";
import { Button } from "../../components";
import { cx } from "../../components/cx";
import { announce } from "../../lib/announce";
import { errorTone } from "../../lib/errors";
import { fmtClientId } from "../../lib/format";
import {
  cancelOrder,
  checkUnknownOrder,
  dismissUnknownOrder,
  resubmitUnknownOrder,
} from "../../lib/ipc";
import { toAppError, type AppError, type Order, type UnknownOrderStatus } from "../../lib/types";
import { orderSummary } from "./orderFormat";
import { useTicketStore } from "./useTicketStore";

/** Why Replace is unavailable for `order`, or undefined when it can be replaced. */
export function replaceBlockedReason(order: Order): string | undefined {
  if (order.status === "PENDING_CANCEL") return "A cancel is pending for this order";
  if (order.status === "PENDING_REPLACE") return "A replace is already pending for this order";
  if (order.order_type === "OTHER") return "This order type can't be replaced here";
  return undefined;
}

function ActionError({ error }: { error: AppError }) {
  return (
    <span
      role="alert"
      className={cx(
        "max-w-[240px] text-[12px] whitespace-normal",
        errorTone(error) === "live" ? "text-live-text" : "text-loss-text",
      )}
    >
      {error.message}
      {error.requestId && (
        <>
          {" "}
          <span className="font-num select-all">({error.requestId})</span>
        </>
      )}
    </span>
  );
}

export const SEND_AGAIN_READY =
  "A new preview with a new client ID is in Batch preview. Nothing was sent: submit it to send.";

/**
 * UNKNOWN rows (SAFETY.md §5, UI_SPEC §5.4): "Check now" (any state; one lookup by client
 * ID, GET only), and for rows not found after the automatic checks "Dismiss" and
 * "Send again…". "Send again…" only builds a **new** preview (new client ID) and loads it
 * into Batch preview; the user still has to press Submit and confirm the native dialog.
 */
export function UnknownRowActions({ row }: { row: UnknownOrderStatus }) {
  const setPreview = useTicketStore((s) => s.setPreview);
  const [busy, setBusy] = useState<"check" | "dismiss" | "resend" | null>(null);
  const busyRef = useRef(false);
  const [error, setError] = useState<AppError | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const id = row.clientOrderId;
  const notFound = row.state === "not_found";

  async function run(kind: "check" | "dismiss" | "resend") {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(kind);
    setError(null);
    setNote(null);
    try {
      if (kind === "check") {
        const result = await checkUnknownOrder(id);
        const text = result.found
          ? "Found at ClearStreet. It now appears with the open orders."
          : "Not found at ClearStreet yet.";
        setNote(text);
        announce(text);
      } else if (kind === "dismiss") {
        await dismissUnknownOrder(id);
        announce("Dismissed.");
      } else {
        const preview = await resubmitUnknownOrder(id);
        setPreview(preview, "resubmit");
        setNote(SEND_AGAIN_READY);
        announce(SEND_AGAIN_READY);
      }
    } catch (e) {
      const err = toAppError(e);
      setError(err);
      announce(err.message);
    } finally {
      busyRef.current = false;
      setBusy(null);
    }
  }

  const label = fmtClientId(id);
  return (
    <div className="flex flex-col items-start gap-1">
      <div className="flex items-center gap-1.5">
        <Button
          size="sm"
          variant="secondary"
          disabled={busy !== null}
          aria-label={`Check now ${label}`}
          onClick={() => void run("check")}
        >
          {busy === "check" ? "Checking…" : "Check now"}
        </Button>
        {notFound && (
          <>
            <Button
              size="sm"
              variant="secondary"
              disabled={busy !== null}
              aria-label={`Dismiss ${label}`}
              onClick={() => void run("dismiss")}
            >
              Dismiss
            </Button>
            <Button
              size="sm"
              variant="secondary"
              disabled={busy !== null}
              aria-label={`Send again ${label}`}
              onClick={() => void run("resend")}
            >
              Send again…
            </Button>
          </>
        )}
      </div>
      {note && (
        <span role="status" className="max-w-[240px] text-[12px] whitespace-normal text-text-2">
          {note}
        </span>
      )}
      {error && <ActionError error={error} />}
    </div>
  );
}

/**
 * The one cancel path for a single order in the UI: `cancel_order` (Rust reads the order,
 * raises the native "Cancel this order?" dialog, sends one cancel, never retried). The
 * safe button (`cancelled_by_user`) is not an error. Used by the order rows and by Omni's
 * "SUGGESTED CANCEL" card.
 */
function useCancelOrder(orderId: string, summary: string, disabled: boolean) {
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [error, setError] = useState<AppError | null>(null);
  const [requested, setRequested] = useState(false);

  async function cancel() {
    if (busyRef.current || disabled) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await cancelOrder(orderId);
      setRequested(true);
      announce(`Cancel requested for ${summary}.`);
    } catch (e) {
      const err = toAppError(e);
      if (err.kind !== "cancelled_by_user") {
        setError(err);
        announce(err.message);
      }
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  return { busy, error, requested, cancel };
}

export type CancelOrderButtonProps = {
  orderId: string;
  /** Order line for the accessible name and the announcement, e.g. "BUY 10 TSLA LMT 48.00". */
  summary: string;
  /** Visible label. Default "Cancel". */
  label?: string;
  /** Why the cancel can't be started (shown as the tooltip); disables the button. */
  disabledReason?: string;
};

/**
 * A single-order cancel button with its error line. Rust raises the native dialog; nothing
 * is sent unless the user presses its confirm button.
 */
export function CancelOrderButton({
  orderId,
  summary,
  label = "Cancel",
  disabledReason,
}: CancelOrderButtonProps) {
  const { busy, error, requested, cancel } = useCancelOrder(
    orderId,
    summary,
    disabledReason !== undefined,
  );
  return (
    <div className="flex flex-col items-start gap-1">
      <Button
        size="sm"
        variant="secondary"
        disabled={busy || disabledReason !== undefined}
        title={disabledReason}
        aria-label={`${label.replace(/…$/, "")} ${summary}`}
        onClick={() => void cancel()}
      >
        {busy ? "Cancelling…" : label}
      </Button>
      {requested && (
        <span role="status" className="text-[12px] text-text-2">
          Cancel requested.
        </span>
      )}
      {error && <ActionError error={error} />}
    </div>
  );
}

/** "Replace" / "Cancel" for one open order. */
export function OrderRowActions({ order }: { order: Order }) {
  const openReplace = useTicketStore((s) => s.openReplace);
  const summary = orderSummary(order);
  const replaceReason = replaceBlockedReason(order);
  const cancelPending = order.status === "PENDING_CANCEL";
  const { busy, error, cancel: onCancel } = useCancelOrder(order.id, summary, cancelPending);

  return (
    <div className="flex flex-col items-start gap-1">
      <div className="flex items-center gap-1.5">
        <Button
          size="sm"
          variant="secondary"
          disabled={busy || replaceReason !== undefined}
          title={replaceReason}
          aria-label={`Replace ${summary}`}
          onClick={() => openReplace(order)}
        >
          Replace
        </Button>
        <Button
          size="sm"
          variant="secondary"
          disabled={busy || cancelPending}
          title={cancelPending ? "A cancel is pending for this order" : undefined}
          aria-label={`Cancel ${summary}`}
          onClick={() => void onCancel()}
        >
          {busy ? "Cancelling…" : "Cancel"}
        </Button>
      </div>
      {error && <ActionError error={error} />}
    </div>
  );
}
