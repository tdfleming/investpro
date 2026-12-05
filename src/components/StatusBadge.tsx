import { Badge, type BadgeTone } from "./Badge";

/** ClearStreet order status enum (docs/clearstreet-openapi.yaml `OrderStatus`). */
export type OrderStatus =
  | "PENDING_NEW"
  | "QUEUED"
  | "PENDING_TRIGGER"
  | "NEW"
  | "PARTIALLY_FILLED"
  | "FILLED"
  | "CANCELED"
  | "REJECTED"
  | "EXPIRED"
  | "PENDING_CANCEL"
  | "PENDING_REPLACE"
  | "REPLACED"
  | "DONE_FOR_DAY"
  | "STOPPED"
  | "SUSPENDED"
  | "CALCULATED"
  | "OTHER";

export const ORDER_STATUSES: readonly OrderStatus[] = [
  "PENDING_NEW",
  "QUEUED",
  "PENDING_TRIGGER",
  "NEW",
  "PARTIALLY_FILLED",
  "FILLED",
  "CANCELED",
  "REJECTED",
  "EXPIRED",
  "PENDING_CANCEL",
  "PENDING_REPLACE",
  "REPLACED",
  "DONE_FOR_DAY",
  "STOPPED",
  "SUSPENDED",
  "CALCULATED",
  "OTHER",
];

/** UI_SPEC §5.4 status badge colours. */
export function statusTone(status: OrderStatus | "UNKNOWN"): BadgeTone {
  switch (status) {
    case "NEW":
    case "PENDING_NEW":
    case "QUEUED":
    case "PENDING_TRIGGER":
    case "PARTIALLY_FILLED":
      return "info";
    case "FILLED":
      return "gain";
    case "REJECTED":
    case "EXPIRED":
    case "STOPPED":
    case "SUSPENDED":
      return "loss";
    case "UNKNOWN":
      return "live";
    case "CANCELED":
    case "REPLACED":
    case "DONE_FOR_DAY":
    case "PENDING_CANCEL":
    case "PENDING_REPLACE":
    case "CALCULATED":
    case "OTHER":
    default:
      return "neutral";
  }
}

export type StatusBadgeProps = {
  status: OrderStatus | "UNKNOWN";
  /**
   * Overrides the text (default: the enum with `_` kept). The Orders list uses
   * "UNKNOWN · CHECKING" for UNKNOWN rows (UI_SPEC §5.4).
   */
  label?: string;
};

/** UI_SPEC §7 StatusBadge: order status → Badge tone per §5.4. */
export function StatusBadge({ status, label }: StatusBadgeProps) {
  return <Badge tone={statusTone(status)}>{label ?? status}</Badge>;
}
