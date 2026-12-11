// Today: plain-language holdings table (UI_SPEC §10.3 item 4). Read-only; rows open the
// instrument page. Money stays a string (CLAUDE.md rule 3).
import { useMemo, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import {
  Badge,
  Button,
  Card,
  Change,
  DataTable,
  EmptyState,
  ErrorState,
  LastUpdated,
  Skeleton,
  Term,
  type DataTableColumn,
} from "../../components";
import { compareDecimal, ratioPercent } from "../../lib/decimal";
import { fmtFixed, fmtMoney } from "../../lib/format";
import type { AppError, BroadFund, Position } from "../../lib/types";
import { TODAY_COPY } from "./copy";
import { findBroadFund } from "./queries";

export type HoldingRow = {
  position: Position;
  name: string | null;
  whatItIs: string;
  /** Percent of equity, 4 decimals ("14.2000"), or null when equity is unknown. */
  sharePct: string | null;
  overLimit: boolean;
};

/** "Broad fund: …", "Single company · {sector}", else "—" (UI_SPEC §10.3). */
export function whatItIs(fund: BroadFund | undefined, sector: string | undefined): string {
  if (fund) return `Broad fund: ${fund.whatItIs}`;
  if (sector) return `Single company · ${sector}`;
  return "—";
}

export function buildHoldingRows(args: {
  positions: readonly Position[];
  equity: string | undefined;
  funds: readonly BroadFund[] | undefined;
  names: ReadonlyMap<string, string>;
  sectors: ReadonlyMap<string, string>;
  limitPct: string;
}): HoldingRow[] {
  const { positions, equity, funds, names, sectors, limitPct } = args;
  const equityPositive = equity !== undefined && compareDecimal(equity, "0") === 1;
  return positions.map((p) => {
    const fund = findBroadFund(funds, p.instrument_id, p.symbol);
    const sharePct = equityPositive ? ratioPercent(p.market_value, equity) : null;
    // Same rule as Rust's position_over_limit: a stock that isn't a core fund.
    const overLimit =
      sharePct !== null &&
      fund === undefined &&
      p.instrument_type === "COMMON_STOCK" &&
      compareDecimal(sharePct, limitPct) === 1;
    return {
      position: p,
      name: fund?.name ?? names.get(p.instrument_id) ?? null,
      whatItIs: whatItIs(
        fund,
        p.instrument_type === "COMMON_STOCK" ? sectors.get(p.instrument_id) : undefined,
      ),
      sharePct,
      overLimit,
    };
  });
}

const COLUMNS: readonly DataTableColumn<HoldingRow>[] = [
  {
    key: "name",
    header: "Name",
    cell: (r) => (
      <span className="flex items-baseline gap-2">
        {r.name && <span className="font-semibold text-text">{r.name}</span>}
        {/* Symbols keep their exact spacing (CLAUDE.md rule 6). */}
        <span className="font-num whitespace-pre text-muted">{r.position.symbol}</span>
      </span>
    ),
  },
  {
    key: "what",
    header: "What it is",
    cell: (r) => <span className="text-text-2">{r.whatItIs}</span>,
  },
  {
    key: "value",
    header: <Term termId="market-value">Value</Term>,
    numeric: true,
    cell: (r) => fmtMoney(r.position.market_value),
  },
  {
    key: "gain",
    header: <Term termId="unrealized">Gain since you bought</Term>,
    numeric: true,
    cell: (r) =>
      r.position.unrealized_pnl ? (
        <Change
          value={r.position.unrealized_pnl}
          pct={r.position.unrealized_pnl_pct ?? undefined}
          pctFormat="percent"
        />
      ) : (
        <span className="text-muted">—</span>
      ),
  },
  {
    key: "share",
    header: <Term termId="portfolio">Share of portfolio</Term>,
    numeric: true,
    cell: (r) => (
      <span className="inline-flex items-center justify-end gap-2">
        {r.overLimit && <Badge tone="live">{TODAY_COPY.holdings.overLimit}</Badge>}
        <span>{r.sharePct === null ? "—" : `${fmtFixed(r.sharePct, 1)}%`}</span>
      </span>
    ),
  },
];

export type HoldingsCardProps = {
  /** False without a connected account (real money). */
  enabled: boolean;
  rows: readonly HoldingRow[] | undefined;
  isPending: boolean;
  error: AppError | null;
  onRetry: () => void;
  /** `dataUpdatedAt` of the positions query (0 = never). */
  updatedAt: number;
  intervalMs: number;
  /** Under a row (Holdings: "Revisit why you bought it"); null for nothing. */
  belowRow?: (row: HoldingRow) => ReactNode;
};

export function HoldingsCard({
  enabled,
  rows,
  isPending,
  error,
  onRetry,
  updatedAt,
  intervalMs,
  belowRow,
}: HoldingsCardProps) {
  const navigate = useNavigate();
  const at = useMemo(() => (updatedAt > 0 ? new Date(updatedAt).toISOString() : null), [updatedAt]);
  return (
    <Card
      title={TODAY_COPY.holdings.title}
      flush
      actions={
        rows && at ? (
          <LastUpdated at={at} intervalMs={intervalMs} label={TODAY_COPY.holdings.label} />
        ) : undefined
      }
    >
      {!enabled ? (
        <p className="p-4 text-[14px] text-muted">{TODAY_COPY.holdings.noAccount}</p>
      ) : rows ? (
        rows.length === 0 ? (
          <EmptyState
            text={TODAY_COPY.holdings.empty}
            action={
              <Button size="sm" onClick={() => navigate("/discover")}>
                {TODAY_COPY.holdings.openDiscover}
              </Button>
            }
          />
        ) : (
          <DataTable
            caption={TODAY_COPY.holdings.title}
            columns={COLUMNS}
            rows={rows}
            rowKey={(r) => r.position.instrument_id}
            onRowClick={(r) =>
              navigate(`/instrument/${encodeURIComponent(r.position.instrument_id)}`)
            }
            rowLabel={(r) => `${r.name ?? r.position.symbol}, open company page`}
            belowRow={belowRow}
          />
        )
      ) : isPending ? (
        <div className="flex flex-col gap-2 p-4" data-testid="holdings-loading">
          {[0, 1, 2, 3].map((i) => (
            <Skeleton key={i} w="100%" h={28} />
          ))}
        </div>
      ) : error ? (
        <div className="p-4">
          <ErrorState error={error} onRetry={onRetry} />
        </div>
      ) : null}
    </Card>
  );
}
