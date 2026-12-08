// Orders page (`/orders`, docs/UI_SPEC.md §5.4): order ticket on the left; batch preview
// (and, from task P3-08, the order lists) on the right.

import { BatchPreview } from "./BatchPreview";
import { Ticket } from "./Ticket";

export function OrdersPage() {
  return (
    <section aria-labelledby="orders-title" className="flex flex-col gap-4">
      <h1 id="orders-title" className="text-[22px] font-bold text-text">
        Orders
      </h1>
      <div className="flex items-start gap-4">
        <Ticket />
        <div className="flex min-w-0 flex-1 flex-col gap-4">
          <BatchPreview />
          {/* Order lists card (Open / Fills today / All orders) lands with task P3-08. */}
        </div>
      </div>
    </section>
  );
}
