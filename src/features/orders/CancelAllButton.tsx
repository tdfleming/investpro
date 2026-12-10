import { useRef, useState } from "react";
import { Button, Callout } from "../../components";
import { announce } from "../../lib/announce";
import { cancelAllOrders } from "../../lib/ipc";
import { errorTone } from "../../lib/errors";
import { toAppError, type AppError } from "../../lib/types";
import { useOpenOrders, useSelectedAccountId } from "./useOrderData";

/** Live-region text after a cancel-all ClearStreet accepted. */
export function cancelAllMessage(requested: number): string {
  return requested === 0
    ? "No open orders to cancel."
    : `Cancel requested for ${requested} order(s). Watch the order list for the final status.`;
}

/**
 * Top-bar kill switch "Cancel all (n)" (UI_SPEC §4), n = open orders of the selected
 * account from the orders poller. Disabled when n = 0. A click only calls
 * `cancel_all_orders`: Rust reads the open orders, raises the native "Cancel all n open
 * orders?" dialog and sends one cancel-all (allowed with live trading off, never retried).
 * There is deliberately no keyboard shortcut for it (UI_SPEC §8).
 */
export function CancelAllButton() {
  const accountId = useSelectedAccountId();
  const open = useOpenOrders(accountId);
  const count = open.data?.length ?? 0;
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [error, setError] = useState<AppError | null>(null);
  const disabled = count === 0 || busy;

  async function onClick() {
    if (count === 0 || busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const result = await cancelAllOrders();
      announce(cancelAllMessage(result.requested));
    } catch (e) {
      const err = toAppError(e);
      // Safe button in the native dialog: nothing was sent, nothing to say.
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
    <div className="relative">
      <Button
        variant="danger"
        size="sm"
        disabled={disabled}
        aria-disabled={disabled ? "true" : undefined}
        title={count === 0 ? "No open orders" : undefined}
        data-open-count={count}
        onClick={() => void onClick()}
      >
        Cancel all ({count})
      </Button>
      {error && (
        <div className="absolute top-10 right-0 z-20 w-80">
          <Callout tone={errorTone(error)} role="alert">
            <div className="flex flex-col gap-1.5">
              <span>{error.message}</span>
              {error.requestId && (
                <span className="text-[12px]">
                  Request ID: <span className="font-num select-all">{error.requestId}</span>
                </span>
              )}
              <Button size="sm" variant="ghost" className="self-end" onClick={() => setError(null)}>
                Dismiss
              </Button>
            </div>
          </Callout>
        </div>
      )}
    </div>
  );
}
