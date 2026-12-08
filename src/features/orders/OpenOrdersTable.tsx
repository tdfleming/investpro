import type { ReactNode } from "react";
import { DataTable, EmptyState, StatusBadge, type DataTableColumn } from "../../components";
import { fmtClientId, fmtPrice, fmtTime } from "../../lib/format";
import type { Order, UnknownOrderStatus } from "../../lib/types";
import { filledText, orderSummary, tifStrategy } from "./orderFormat";

export const EMPTY_OPEN_TEXT = "No open orders.";
export const EMPTY_ALL_TEXT = "No orders yet.";
export const UNKNOWN_FOOTNOTE =
  "UNKNOWN means the submit timed out. The app looks the order up by its client ID and never resubmits on its own; if it isn't found, you choose whether to send it again.";

/** Renders the ACTIONS cell for an order (P3-10 supplies Replace / Cancel). */
export type OrderActions = (order: Order) => ReactNode;
/** Renders the ACTIONS cell for an UNKNOWN row (P3-07 supplies Check now / Dismiss). */
export type UnknownActions = (row: UnknownOrderStatus) => ReactNode;

type Row = { kind: "order"; order: Order } | { kind: "unknown"; row: UnknownOrderStatus };

/** Order text in mono with `white-space: pre` so OSI symbols keep their spaces. */
export function OrderText({ order }: { order: Order }) {
  return (
    <span className="font-num whitespace-pre text-text tabular-nums">{orderSummary(order)}</span>
  );
}

function ClientId({ id }: { id: string }) {
  return (
    <span className="font-num text-text-2 tabular-nums" title={id}>
      {fmtClientId(id)}
    </span>
  );
}

const STATUS_COL: DataTableColumn<Row> = {
  key: "status",
  header: "Status",
  cell: (r) =>
    r.kind === "order" ? (
      <StatusBadge status={r.order.status} />
    ) : (
      <StatusBadge
        status="UNKNOWN"
        label={r.row.state === "not_found" ? "UNKNOWN · NOT FOUND" : "UNKNOWN · CHECKING"}
      />
    ),
};

const ORDER_COL: DataTableColumn<Row> = {
  key: "order",
  header: "Order",
  cell: (r) =>
    r.kind === "order" ? (
      <OrderText order={r.order} />
    ) : (
      <span className="text-text-2">Submit outcome unknown</span>
    ),
};

const FILLED_COL: DataTableColumn<Row> = {
  key: "filled",
  header: "Filled",
  numeric: true,
  cell: (r) => (r.kind === "order" ? filledText(r.order) : "—"),
};

const TIF_COL: DataTableColumn<Row> = {
  key: "tif",
  header: "TIF · Strategy",
  cell: (r) => (r.kind === "order" ? tifStrategy(r.order) : "—"),
};

const CLIENT_COL: DataTableColumn<Row> = {
  key: "client",
  header: "Client ID",
  cell: (r) => <ClientId id={r.kind === "order" ? r.order.client_order_id : r.row.clientOrderId} />,
};

function rowKey(r: Row): string {
  return r.kind === "order" ? `o:${r.order.id}` : `u:${r.row.clientOrderId}`;
}

export type OpenOrdersTableProps = {
  orders: readonly Order[];
  /** Unknown-outcome rows from `order-update`; `found` rows are not shown (they're open orders now). */
  unknown?: readonly UnknownOrderStatus[];
  /** ACTIONS slot for orders. Omitted → no ACTIONS column (P3-10 adds Replace / Cancel). */
  actions?: OrderActions;
  /** ACTIONS slot for UNKNOWN rows (P3-07 adds Check now / Dismiss). */
  unknownActions?: UnknownActions;
};

/** Rows shown in the Open tab: unknown (checking / not found) first, then open orders. */
export function openRows(
  orders: readonly Order[],
  unknown: readonly UnknownOrderStatus[] = [],
): Row[] {
  const pending: Row[] = unknown
    .filter((u) => u.state !== "found")
    .map((row) => ({ kind: "unknown", row }));
  return [...pending, ...orders.map((order): Row => ({ kind: "order", order }))];
}

/** UI_SPEC §5.4 Open tab: STATUS, ORDER, FILLED, TIF · STRATEGY, CLIENT ID, ACTIONS. */
export function OpenOrdersTable({
  orders,
  unknown = [],
  actions,
  unknownActions,
}: OpenOrdersTableProps) {
  const rows = openRows(orders, unknown);
  if (rows.length === 0) {
    return <EmptyState text={EMPTY_OPEN_TEXT} />;
  }
  const hasUnknown = rows.some((r) => r.kind === "unknown");
  const columns: DataTableColumn<Row>[] = [STATUS_COL, ORDER_COL, FILLED_COL, TIF_COL, CLIENT_COL];
  if (actions || unknownActions) {
    columns.push({
      key: "actions",
      header: "Actions",
      cell: (r) =>
        r.kind === "order" ? (actions?.(r.order) ?? null) : (unknownActions?.(r.row) ?? null),
    });
  }
  return (
    <div className="flex flex-col">
      <DataTable
        caption="Open orders"
        columns={columns}
        rows={rows}
        rowKey={rowKey}
        density={actions || unknownActions ? "comfortable" : "compact"}
      />
      {hasUnknown && <p className="px-4 py-3 text-[12px] text-muted">{UNKNOWN_FOOTNOTE}</p>}
    </div>
  );
}

const ALL_COLUMNS: readonly DataTableColumn<Order>[] = [
  { key: "status", header: "Status", cell: (o) => <StatusBadge status={o.status} /> },
  { key: "order", header: "Order", cell: (o) => <OrderText order={o} /> },
  { key: "filled", header: "Filled", numeric: true, cell: filledText },
  {
    key: "avg",
    header: "Avg price",
    numeric: true,
    cell: (o) => (o.average_fill_price ? fmtPrice(o.average_fill_price) : "—"),
  },
  { key: "tif", header: "TIF · Strategy", cell: tifStrategy },
  { key: "client", header: "Client ID", cell: (o) => <ClientId id={o.client_order_id} /> },
  {
    key: "updated",
    header: "Updated",
    numeric: true,
    cell: (o) => fmtTime(o.updated_at),
  },
];

/** "All orders" tab: every order, any status. */
export function AllOrdersTable({ orders }: { orders: readonly Order[] }) {
  if (orders.length === 0) {
    return <EmptyState text={EMPTY_ALL_TEXT} />;
  }
  return (
    <DataTable caption="All orders" columns={ALL_COLUMNS} rows={orders} rowKey={(o) => o.id} />
  );
}
