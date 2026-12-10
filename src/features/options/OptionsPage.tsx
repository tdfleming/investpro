// Options landing screen (`/options`, UI_SPEC §5.12, TASKS.md P8-02): underlying search →
// `/options/:underlyingId`, contracts expiring in the next 7 days flagged ITM / near the
// money, held option positions, and the existing "Option instructions" list.
//
// Data: `get_option_positions` (Rust reads the OSI fields and applies the expiry-reminder
// moneyness rule; nothing here re-implements it) and `list_option_instructions`.
//
// Read-only. The only path to an instruction is the existing "Instruction…" button → the
// instruction dialog → `submit_option_instruction` (Rust's gate and native confirm).
import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import {
  Badge,
  Button,
  Callout,
  Card,
  Change,
  DataTable,
  EmptyState,
  ErrorState,
  Price,
  Qty,
  Skeleton,
  type DataTableColumn,
} from "../../components";
import { fmtMoney } from "../../lib/format";
import { getOptionPositions } from "../../lib/ipc";
import { toAppError, type Moneyness, type OptionPositionRow, type Position } from "../../lib/types";
import { SearchBox } from "../market/SearchBox";
import { useSelectedAccountId } from "../orders/useOrderData";
import { fmtExpiry } from "./ChainPage";
import { InstructionButton, useInstructionDialog } from "./InstructionButton";
import { InstructionsList } from "./InstructionsList";
import { isInstructable } from "./instructionSchema";

export const PAGE_TITLE = "Options";
export const SEARCH_TITLE = "Find an underlying";
export const SEARCH_TEXT = "Search for a stock or ETF to open its option chain.";
export const SEARCH_LABEL = "Search underlyings for options";
export const UPCOMING_TITLE = "Expiring in the next 7 days";
export const UPCOMING_NOTE =
  "ITM: the underlying is past the strike. Near the money: within 2% of the strike. The same rule as the expiry-day reminders.";
export const UPCOMING_EMPTY_TEXT = "None of your option contracts expire in the next 7 days.";
export const PRICES_UNAVAILABLE_TITLE = "Couldn't get underlying prices.";
export const PRICES_UNAVAILABLE_TEXT =
  "ITM and near-the-money flags aren't shown, so check these contracts yourself. Refresh to try again.";
/** Moneyness badge for an upcoming row Rust couldn't price (never "—", which means far OTM). */
export const UNPRICED_LABEL = "No price — check yourself";
export const POSITIONS_TITLE = "Option positions";
export const NO_OPTION_POSITIONS_TEXT =
  "No option positions. Search for an underlying above to see its option chain.";

/** Re-read this often while the screen is open (positions and underlying prices). */
export const OPTION_POSITIONS_REFRESH_MS = 60_000;

/** Account-scoped, so switching accounts never shows another account's positions. */
export const optionPositionsKey = (accountId: number | undefined) =>
  ["optionPositions", accountId] as const;

export const optionsPath = (underlyingId: string) => `/options/${encodeURIComponent(underlyingId)}`;

const DASH = "—";

export const MONEYNESS_LABEL: Record<Moneyness, string> = {
  ITM: "ITM",
  NEAR: "Near the money",
};

/** "Today" / "Tomorrow" / "In 3 days" / "Expired" (from Rust's New York day count). */
export function daysText(days: number | null): string {
  if (days === null) return "";
  if (days < 0) return "Expired";
  if (days === 0) return "Today";
  if (days === 1) return "Tomorrow";
  return `In ${days} days`;
}

function typeText(row: OptionPositionRow): string {
  if (row.optionType === "CALL") return "Call";
  if (row.optionType === "PUT") return "Put";
  return "Option";
}

function isShort(p: Position): boolean {
  return p.position_type === "SHORT" || p.quantity.trim().startsWith("-");
}

function Contract({
  row,
  onInstruct,
}: {
  row: OptionPositionRow;
  onInstruct: (p: Position) => void;
}) {
  return (
    <span className="flex items-baseline gap-2">
      {/* Exact OSI symbol, spaces kept (CLAUDE.md rule 6). */}
      <span className="font-num font-semibold whitespace-pre text-text">{row.position.symbol}</span>
      {isInstructable(row.position) && (
        <InstructionButton position={row.position} onOpen={onInstruct} />
      )}
    </span>
  );
}

function ExpiryCell({ row }: { row: OptionPositionRow }) {
  if (!row.expiry) return <span className="text-muted">{DASH}</span>;
  return (
    <span className="flex flex-col">
      <span className="text-text">{fmtExpiry(row.expiry)}</span>
      <span className="text-[12px] text-muted">{daysText(row.daysToExpiry)}</span>
    </span>
  );
}

function priceOrDash(value: string | null | undefined) {
  return value ? <Price value={value} /> : <span className="text-muted">{DASH}</span>;
}

function MoneynessCell({ row }: { row: OptionPositionRow }) {
  // Unpriced ≠ out of the money: say so instead of showing the far-OTM dash.
  if (row.unpriced) return <Badge tone="neutral">{UNPRICED_LABEL}</Badge>;
  const value = row.moneyness;
  if (!value) return <span className="text-muted">{DASH}</span>;
  return <Badge tone={value === "ITM" ? "info" : "outline"}>{MONEYNESS_LABEL[value]}</Badge>;
}

function upcomingColumns(
  onInstruct: (p: Position) => void,
): readonly DataTableColumn<OptionPositionRow>[] {
  return [
    {
      key: "contract",
      header: "Contract",
      cell: (r) => <Contract row={r} onInstruct={onInstruct} />,
    },
    { key: "expires", header: "Expires", cell: (r) => <ExpiryCell row={r} /> },
    { key: "type", header: "Type", cell: (r) => typeText(r) },
    { key: "strike", header: "Strike", numeric: true, cell: (r) => priceOrDash(r.strike) },
    {
      key: "qty",
      header: "Qty",
      numeric: true,
      cell: (r) => (
        <Qty
          value={r.position.quantity}
          className={isShort(r.position) ? "text-live" : undefined}
        />
      ),
    },
    {
      key: "underlying",
      header: "Underlying",
      numeric: true,
      cell: (r) => priceOrDash(r.underlyingPrice),
    },
    { key: "flag", header: "Moneyness", cell: (r) => <MoneynessCell row={r} /> },
  ];
}

function PnlCell({ value, pct }: { value?: string | null; pct?: string | null }) {
  if (!value) return <span className="text-muted">{DASH}</span>;
  return <Change value={value} pct={pct ?? undefined} pctFormat="percent" />;
}

function positionColumns(
  onInstruct: (p: Position) => void,
): readonly DataTableColumn<OptionPositionRow>[] {
  return [
    {
      key: "contract",
      header: "Contract",
      cell: (r) => <Contract row={r} onInstruct={onInstruct} />,
    },
    { key: "type", header: "Type", cell: (r) => typeText(r) },
    { key: "expiry", header: "Expiry", cell: (r) => <ExpiryCell row={r} /> },
    { key: "strike", header: "Strike", numeric: true, cell: (r) => priceOrDash(r.strike) },
    {
      key: "qty",
      header: "Qty",
      numeric: true,
      cell: (r) => (
        <Qty
          value={r.position.quantity}
          className={isShort(r.position) ? "text-live" : undefined}
        />
      ),
    },
    {
      key: "avg",
      header: "Avg cost",
      numeric: true,
      cell: (r) => priceOrDash(r.position.avg_price),
    },
    {
      key: "last",
      header: "Last",
      numeric: true,
      cell: (r) => priceOrDash(r.position.instrument_price),
    },
    {
      key: "value",
      header: "Mkt value",
      numeric: true,
      cell: (r) => fmtMoney(r.position.market_value),
    },
    {
      key: "day",
      header: "Day P&L",
      numeric: true,
      cell: (r) => (
        <PnlCell
          value={r.position.daily_unrealized_pnl}
          pct={r.position.daily_unrealized_pnl_pct}
        />
      ),
    },
    {
      key: "unrealised",
      header: "Unrealised",
      numeric: true,
      cell: (r) => (
        <PnlCell value={r.position.unrealized_pnl} pct={r.position.unrealized_pnl_pct} />
      ),
    },
  ];
}

function LoadingRows({ testId }: { testId: string }) {
  return (
    <div className="flex flex-col gap-2 p-4" data-testid={testId}>
      {[0, 1, 2].map((i) => (
        <Skeleton key={i} w="100%" h={28} />
      ))}
    </div>
  );
}

export function OptionsPage() {
  const navigate = useNavigate();
  const accountId = useSelectedAccountId();
  const q = useQuery({
    queryKey: optionPositionsKey(accountId),
    queryFn: getOptionPositions,
    enabled: accountId !== undefined,
    refetchInterval: OPTION_POSITIONS_REFRESH_MS,
  });
  const instruction = useInstructionDialog();
  const upcomingCols = useMemo(() => upcomingColumns(instruction.open), [instruction.open]);
  const positionCols = useMemo(() => positionColumns(instruction.open), [instruction.open]);

  // Row click: the underlying's chain when known, else the contract's instrument page.
  const openRow = (r: OptionPositionRow) => {
    const underlying = r.position.underlying_instrument_id;
    navigate(
      underlying
        ? optionsPath(underlying)
        : `/instrument/${encodeURIComponent(r.position.instrument_id)}`,
    );
  };
  const rowLabel = (r: OptionPositionRow) =>
    r.position.underlying_instrument_id
      ? `${r.position.symbol}, open option chain`
      : `${r.position.symbol}, open instrument page`;

  let upcomingBody;
  let positionsBody;
  if (q.isPending) {
    upcomingBody = <LoadingRows testId="upcoming-loading" />;
    positionsBody = <LoadingRows testId="option-positions-loading" />;
  } else if (q.isError) {
    const error = <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
    upcomingBody = <div className="p-4">{error}</div>;
    positionsBody = <div className="p-4">{error}</div>;
  } else {
    const all = q.data.positions;
    const upcoming = all.filter((r) => r.upcoming);
    const anyUnpriced = q.data.pricesUnavailable || upcoming.some((r) => r.unpriced);
    upcomingBody = (
      <div className="flex flex-col">
        {anyUnpriced && upcoming.length > 0 && (
          <div className="p-4 pb-0">
            <Callout tone="loss" title={PRICES_UNAVAILABLE_TITLE}>
              {PRICES_UNAVAILABLE_TEXT}
            </Callout>
          </div>
        )}
        {upcoming.length === 0 ? (
          <EmptyState text={UPCOMING_EMPTY_TEXT} />
        ) : (
          <>
            <p className="px-4 pt-3 text-[12px] text-muted">{UPCOMING_NOTE}</p>
            <DataTable
              caption={UPCOMING_TITLE}
              columns={upcomingCols}
              rows={upcoming}
              rowKey={(r) => r.position.instrument_id}
              onRowClick={openRow}
              rowLabel={rowLabel}
              density="comfortable"
            />
          </>
        )}
      </div>
    );
    positionsBody =
      all.length === 0 ? (
        <EmptyState text={NO_OPTION_POSITIONS_TEXT} />
      ) : (
        <DataTable
          caption={POSITIONS_TITLE}
          columns={positionCols}
          rows={all}
          rowKey={(r) => r.position.instrument_id}
          onRowClick={openRow}
          rowLabel={rowLabel}
          density="comfortable"
        />
      );
  }

  const refresh = (
    <Button size="sm" onClick={() => void q.refetch()} disabled={accountId === undefined}>
      Refresh
    </Button>
  );

  return (
    <section className="flex flex-col gap-4">
      <h1 className="text-[22px] font-bold text-text">{PAGE_TITLE}</h1>
      <Card title={SEARCH_TITLE}>
        <div className="flex flex-col gap-3">
          <p className="text-[14px] text-text-2">{SEARCH_TEXT}</p>
          <SearchBox
            label={SEARCH_LABEL}
            globalShortcut={false}
            className="w-80"
            onSelect={(inst) => navigate(optionsPath(inst.id))}
          />
        </div>
      </Card>
      <Card title={UPCOMING_TITLE} flush actions={refresh}>
        {upcomingBody}
      </Card>
      <Card title={POSITIONS_TITLE} flush>
        {positionsBody}
      </Card>
      <InstructionsList />
      {instruction.dialog}
    </section>
  );
}
