import { Button } from "../../components";
import { useOpenOrders, useSelectedAccountId } from "./useOrderData";

/**
 * Top-bar kill switch "Cancel all (n)" (UI_SPEC §4), n = open orders of the selected
 * account from the orders poller.
 *
 * TODO(P3-10): wire the click to `cancel_all_orders` (Rust raises the native dialog).
 * Until then the button is always disabled and calls nothing: it must never reach a
 * cancel endpoint from here.
 */
export function CancelAllButton() {
  const accountId = useSelectedAccountId();
  const open = useOpenOrders(accountId);
  const count = open.data?.length ?? 0;
  const title = count === 0 ? "No open orders" : "Cancel all isn't available yet";
  return (
    <Button
      variant="danger"
      size="sm"
      disabled
      aria-disabled="true"
      title={title}
      data-open-count={count}
    >
      Cancel all ({count})
    </Button>
  );
}
