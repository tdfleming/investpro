// "Option instructions" list (UI_SPEC §5.7, as built: a card on the Orders page under the
// order lists). ClearStreet's instructions plus the local REJECTED / UNKNOWN rows that its
// list never shows (rejections only come back in the POST response, SAFETY.md §5).
// Read-only: nothing here sends, cancels or re-sends an instruction.
import { Badge, Button, Card, DataTable, EmptyState, ErrorState, Skeleton } from "../../components";
import type { BadgeTone, DataTableColumn } from "../../components";
import { fmtQty, fmtTime } from "../../lib/format";
import { toAppError, type InstructionList, type InstructionType } from "../../lib/types";
import { useSelectedAccountId } from "../orders/useOrderData";
import { useInstructions } from "./instructionQueries";
import { TYPE_LABEL } from "./instructionSchema";

export const LIST_TITLE = "Option instructions";
export const EMPTY_TEXT =
  "No option instructions yet. Use Instruction… on a held contract in Portfolio or the options chain.";
export const UNKNOWN_DETAIL =
  "Not confirmed by ClearStreet and not in its list. Check with ClearStreet before sending another.";

export type InstructionRow = {
  key: string;
  /** Exact OSI symbol. */
  symbol: string;
  type: string;
  quantity: string;
  status: string;
  detail: string;
  at: string | null;
  local: boolean;
};

function typeLabel(t: string): string {
  return t in TYPE_LABEL ? TYPE_LABEL[t as InstructionType] : t;
}

/** Local rows first (they need attention), then ClearStreet's, newest first within each. */
export function instructionRows(list: InstructionList): InstructionRow[] {
  const local: InstructionRow[] = list.localRejected.map((l) => ({
    key: l.clientInstructionId,
    symbol: l.osiSymbol,
    type: typeLabel(l.instructionType),
    quantity: l.quantity,
    status: l.status,
    detail:
      l.status === "UNKNOWN"
        ? UNKNOWN_DETAIL
        : [l.rejectionDescription, l.rejectionReason ? `(${l.rejectionReason})` : ""]
            .filter(Boolean)
            .join(" "),
    at: l.createdAt,
    local: true,
  }));
  const remote: InstructionRow[] = list.remote.map((r) => ({
    key: r.client_instruction_id || r.id,
    symbol: r.symbol,
    type: typeLabel(r.instruction_type),
    quantity: r.quantity,
    status: r.status,
    detail:
      r.rejection?.description ??
      r.rejection_reason ??
      (r.accepted_quantity ? `Accepted ${r.accepted_quantity}` : ""),
    at: r.updated_at ?? r.created_at ?? null,
    local: false,
  }));
  const byTime = (a: InstructionRow, b: InstructionRow) => (b.at ?? "").localeCompare(a.at ?? "");
  return [...local.sort(byTime), ...remote.sort(byTime)];
}

export function statusTone(status: string): BadgeTone {
  switch (status) {
    case "ACCEPTED":
      return "gain";
    case "SENT":
    case "CANCEL_REQUESTED":
      return "info";
    case "REJECTED":
    case "CANCEL_FAILED":
      return "loss";
    case "UNKNOWN":
      return "live";
    case "CANCELLED":
      return "neutral";
    default:
      return "outline";
  }
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "Dec 9 14:30:00" in local time (display only). */
function fmtWhen(iso: string | null): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "—";
  return `${MONTHS[d.getMonth()]} ${d.getDate()} ${fmtTime(iso)}`;
}

const COLUMNS: readonly DataTableColumn<InstructionRow>[] = [
  {
    key: "contract",
    header: "Contract",
    // Exact OSI symbol (CLAUDE.md rule 6).
    cell: (r) => <span className="font-num whitespace-pre text-text">{r.symbol}</span>,
  },
  { key: "type", header: "Type", cell: (r) => r.type },
  { key: "qty", header: "Qty", numeric: true, cell: (r) => fmtQty(r.quantity) },
  {
    key: "status",
    header: "Status",
    cell: (r) => <Badge tone={statusTone(r.status)}>{r.status}</Badge>,
  },
  {
    key: "detail",
    header: "Detail",
    cell: (r) => <span className="text-[12px] text-text-2">{r.detail || "—"}</span>,
  },
  {
    key: "at",
    header: "Updated",
    cell: (r) => <span className="text-muted">{fmtWhen(r.at)}</span>,
  },
];

export function InstructionsList() {
  const accountId = useSelectedAccountId();
  const q = useInstructions(accountId);

  let body;
  if (q.isPending) {
    body = (
      <div className="flex flex-col gap-2 p-4" data-testid="instructions-loading">
        {[0, 1].map((i) => (
          <Skeleton key={i} w="100%" h={28} />
        ))}
      </div>
    );
  } else if (q.isError) {
    body = (
      <div className="p-4">
        <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />
      </div>
    );
  } else {
    const rows = instructionRows(q.data);
    body =
      rows.length === 0 ? (
        <EmptyState text={EMPTY_TEXT} />
      ) : (
        <DataTable
          caption={LIST_TITLE}
          columns={COLUMNS}
          rows={rows}
          rowKey={(r) => r.key}
          density="comfortable"
        />
      );
  }

  return (
    <Card
      title={LIST_TITLE}
      flush
      actions={
        <Button size="sm" onClick={() => void q.refetch()} disabled={accountId === undefined}>
          Refresh
        </Button>
      }
    >
      {body}
    </Card>
  );
}
