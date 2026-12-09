import { DataTable, EmptyState, Price, Qty, type DataTableColumn } from "../../components";
import { fmtTime } from "../../lib/format";
import type { Execution } from "../../lib/types";
import { orderSymbol } from "./orderFormat";

export const EMPTY_FILLS_TEXT = "No fills today.";

const COLUMNS: readonly DataTableColumn<Execution>[] = [
  {
    key: "time",
    header: "Time",
    cell: (e) => <span className="font-num tabular-nums">{fmtTime(e.transaction_time)}</span>,
  },
  {
    key: "side",
    header: "Side",
    cell: (e) => (
      <span className={e.side === "BUY" ? "text-gain" : e.side === "SELL" ? "text-loss-text" : ""}>
        {e.side}
      </span>
    ),
  },
  {
    key: "symbol",
    header: "Symbol",
    // OSI symbols keep their exact spacing (CLAUDE.md rule 6).
    cell: (e) => <span className="font-num font-semibold whitespace-pre">{orderSymbol(e)}</span>,
  },
  { key: "qty", header: "Qty", numeric: true, cell: (e) => <Qty value={e.quantity} /> },
  {
    key: "price",
    header: "Price",
    numeric: true,
    cell: (e) => (e.price ? <Price value={e.price} /> : <span className="text-muted">—</span>),
  },
  { key: "venue", header: "Venue", cell: (e) => e.venue ?? "—" },
];

/** "Fills today" tab (UI_SPEC §5.4): today's executions, newest first. */
export function FillsTable({ fills }: { fills: readonly Execution[] }) {
  if (fills.length === 0) {
    return <EmptyState text={EMPTY_FILLS_TEXT} />;
  }
  return <DataTable caption="Fills today" columns={COLUMNS} rows={fills} rowKey={(e) => e.id} />;
}
