// Orders page (`/orders`, docs/UI_SPEC.md §5.4): order ticket on the left (or the ticket
// in "Replace order" mode while an order is being replaced); batch preview and the order
// lists on the right, then the option instructions list (UI_SPEC §5.7, P6-04).

import { InstructionsList } from "../options/InstructionsList";
import { BatchPreview } from "./BatchPreview";
import { OrderLists } from "./OrderLists";
import { OrderRowActions, UnknownRowActions } from "./OrderRowActions";
import { ReplaceTicket } from "./ReplaceTicket";
import { Ticket } from "./Ticket";
import { useTicketStore } from "./useTicketStore";

export function OrdersPage() {
  const replaceTarget = useTicketStore((s) => s.replaceTarget);
  const replaceSuggested = useTicketStore((s) => s.replaceSuggested);
  const replaceNonce = useTicketStore((s) => s.replaceNonce);
  return (
    <section aria-labelledby="orders-title" className="flex flex-col gap-4">
      <h1 id="orders-title" className="text-[22px] font-bold text-text">
        Orders
      </h1>
      <div className="flex items-start gap-4">
        {replaceTarget && (
          <ReplaceTicket
            key={`${replaceTarget.id}:${replaceNonce}`}
            order={replaceTarget}
            suggested={replaceSuggested}
          />
        )}
        {/* Kept mounted (hidden) while replacing so a half-filled ticket isn't lost. */}
        <div className="shrink-0" hidden={replaceTarget !== null}>
          <Ticket />
        </div>
        <div className="flex min-w-0 flex-1 flex-col gap-4">
          <BatchPreview />
          <OrderLists
            actions={(order) => <OrderRowActions order={order} />}
            unknownActions={(row) => <UnknownRowActions row={row} />}
          />
          <InstructionsList />
        </div>
      </div>
    </section>
  );
}
