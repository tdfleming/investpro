import { useMemo } from "react";
import { useNavigate } from "react-router-dom";
import {
  Button,
  Change,
  DataTable,
  EmptyState,
  Price,
  Qty,
  Skeleton,
  type DataTableColumn,
} from "../../components";
import { fmtMoney } from "../../lib/format";
import type { Position } from "../../lib/types";
import { InstructionButton, useInstructionDialog } from "../options/InstructionButton";
import { isInstructable } from "../options/instructionSchema";

// OSI: 6-char padded root, YYMMDD, C/P, 8-digit strike (e.g. "TSLA  250117C00190000").
const OSI = /^.{6}\d{6}([CP])\d{8}$/;

/** Kind shown under the symbol (UI_SPEC §5.3: Stock/ETF/Call/Put). */
export function positionKind(p: Position): string {
  switch (p.instrument_type) {
    case "OPTION": {
      const m = OSI.exec(p.symbol);
      if (m) return m[1] === "C" ? "Call" : "Put";
      return "Option";
    }
    // The positions endpoint doesn't say whether a common stock is an ETF.
    case "COMMON_STOCK":
      return "Stock";
    case "INDEX":
      return "Index";
    case "CASH":
      return "Cash";
    default:
      return "Other";
  }
}

function isShort(p: Position): boolean {
  return p.position_type === "SHORT" || p.quantity.trim().startsWith("-");
}

function PnlCell({ value, pct }: { value?: string | null; pct?: string | null }) {
  if (!value) return <span className="text-muted">—</span>;
  return <Change value={value} pct={pct ?? undefined} pctFormat="percent" />;
}

/** Columns; long option rows get an "Instruction…" button (UI_SPEC §5.7). */
function columns(onInstruct: (p: Position) => void): readonly DataTableColumn<Position>[] {
  return [
    {
      key: "symbol",
      header: "Symbol",
      cell: (p) => (
        <span className="flex items-baseline gap-2">
          {/* OSI symbols keep their exact spacing (CLAUDE.md rule 6). */}
          <span className="font-num font-semibold whitespace-pre text-text">{p.symbol}</span>
          <span className="text-[12px] text-muted">{positionKind(p)}</span>
          {isInstructable(p) && <InstructionButton position={p} onOpen={onInstruct} />}
        </span>
      ),
    },
    {
      key: "qty",
      header: "Qty",
      numeric: true,
      cell: (p) => <Qty value={p.quantity} className={isShort(p) ? "text-live" : undefined} />,
    },
    {
      key: "avg",
      header: "Avg cost",
      numeric: true,
      cell: (p) =>
        p.avg_price ? <Price value={p.avg_price} /> : <span className="text-muted">—</span>,
    },
    {
      key: "last",
      header: "Last",
      numeric: true,
      cell: (p) =>
        p.instrument_price ? (
          <Price value={p.instrument_price} />
        ) : (
          <span className="text-muted">—</span>
        ),
    },
    {
      key: "value",
      header: "Mkt value",
      numeric: true,
      cell: (p) => fmtMoney(p.market_value),
    },
    {
      key: "day",
      header: "Day P&L",
      numeric: true,
      cell: (p) => <PnlCell value={p.daily_unrealized_pnl} pct={p.daily_unrealized_pnl_pct} />,
    },
    {
      key: "unrealised",
      header: "Unrealised",
      numeric: true,
      cell: (p) => <PnlCell value={p.unrealized_pnl} pct={p.unrealized_pnl_pct} />,
    },
  ];
}

export const EMPTY_POSITIONS_TEXT =
  "No positions yet. Search for a symbol to place your first order.";

export function PositionsTable({ positions }: { positions: readonly Position[] }) {
  const navigate = useNavigate();
  const instruction = useInstructionDialog();
  const cols = useMemo(() => columns(instruction.open), [instruction.open]);
  if (positions.length === 0) {
    return (
      <EmptyState
        text={EMPTY_POSITIONS_TEXT}
        action={
          <Button size="sm" onClick={() => navigate("/markets")}>
            Browse markets
          </Button>
        }
      />
    );
  }
  return (
    <>
      <DataTable
        caption="Positions"
        columns={cols}
        rows={positions}
        rowKey={(p) => p.instrument_id}
        onRowClick={(p) => navigate(`/instrument/${encodeURIComponent(p.instrument_id)}`)}
        rowLabel={(p) => `${p.symbol}, open instrument page`}
      />
      {instruction.dialog}
    </>
  );
}

export function PositionsSkeleton() {
  return (
    <div className="flex flex-col gap-2 p-4" data-testid="positions-loading">
      {[0, 1, 2, 3, 4].map((i) => (
        <Skeleton key={i} w="100%" h={28} />
      ))}
    </div>
  );
}
