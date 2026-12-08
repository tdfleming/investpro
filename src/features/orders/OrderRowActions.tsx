// ACTIONS cells of the Open orders table (docs/UI_SPEC.md §5.4).
//
// Open orders: "Replace" (opens the ticket in Replace order mode) and "Cancel" (Rust raises
// the native "Cancel this order?" dialog; allowed with live trading off). Nothing here
// sends anything without a native dialog raised by Rust, and nothing is retried.

import { useRef, useState } from "react";
import { Button } from "../../components";
import { announce } from "../../lib/announce";
import { cancelOrder } from "../../lib/ipc";
import { toAppError, type AppError, type Order } from "../../lib/types";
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
    <span role="alert" className="max-w-[240px] text-[12px] whitespace-normal text-loss-text">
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

/** "Replace" / "Cancel" for one open order. */
export function OrderRowActions({ order }: { order: Order }) {
  const openReplace = useTicketStore((s) => s.openReplace);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [error, setError] = useState<AppError | null>(null);
  const summary = orderSummary(order);
  const replaceReason = replaceBlockedReason(order);
  const cancelPending = order.status === "PENDING_CANCEL";

  async function onCancel() {
    if (busyRef.current || cancelPending) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await cancelOrder(order.id);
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
