// Watchlist table (UI_SPEC §5.6): SYMBOL, LAST, CHG, CHG %, BID, ASK, VOLUME, row actions
// "Trade" and "Remove". Live prices come from the quote poller via useQuotes.
import { Link } from "react-router-dom";
import {
  Button,
  Change,
  DataTable,
  decimalSign,
  Price,
  type DataTableColumn,
} from "../../components";
import { cx } from "../../components/cx";
import { fmtPctRaw, fmtQty } from "../../lib/format";
import type { MarketDataSnapshot, WatchlistItemEntry } from "../../lib/types";
import { useQuotes } from "../../lib/useQuotes";
import { instrumentPath } from "../market/instrument";
import { itemInstrumentIds } from "./queries";

const DASH = "—";

export type WatchlistRow = { item: WatchlistItemEntry; snapshot: MarketDataSnapshot | undefined };

/** Pairs each item with its live snapshot. `owner` is the quote subscription key. */
export function useWatchlistRows(
  owner: string,
  items: readonly WatchlistItemEntry[],
): WatchlistRow[] {
  const quotes = useQuotes(owner, itemInstrumentIds(items));
  const byId = new Map(quotes.map((q) => [q.instrumentId, q.snapshot]));
  return items.map((item) => ({
    item,
    snapshot: item.instrument ? byId.get(item.instrument.id) : undefined,
  }));
}

export function rowSymbol(item: WatchlistItemEntry): string {
  return item.instrument?.symbol ?? DASH;
}

/** OSI symbols keep their exact spacing: monospace, `white-space: pre` (CLAUDE.md rule 6). */
export function SymbolCell({ item }: { item: WatchlistItemEntry }) {
  const symbol = rowSymbol(item);
  const cls = "font-num font-semibold whitespace-pre text-text tabular-nums";
  if (!item.instrument) return <span className={cls}>{symbol}</span>;
  return (
    <Link to={instrumentPath(item.instrument.id)} className={cx(cls, "hover:underline")}>
      {symbol}
    </Link>
  );
}

export function PriceOrDash({ value }: { value: string | null | undefined }) {
  return value ? <Price value={value} /> : <span className="font-num">{DASH}</span>;
}

/** Signed, coloured percent that is already a percent ("0.9707" → "+0.97%"). */
export function PctChange({ value }: { value: string | null | undefined }) {
  if (!value) return <span className="font-num">{DASH}</span>;
  const sign = decimalSign(value);
  const tone =
    sign === "positive" ? "text-gain" : sign === "negative" ? "text-loss" : "text-text-2";
  return (
    <span data-sign={sign} className={cx("font-num tabular-nums", tone)}>
      {fmtPctRaw(value)}
    </span>
  );
}

function volume(s: MarketDataSnapshot | undefined): string {
  const v = s?.session.cumulative_volume ?? s?.cumulative_volume;
  return v === null || v === undefined ? DASH : fmtQty(String(v));
}

export type WatchlistTableProps = {
  watchlistName: string;
  rows: readonly WatchlistRow[];
  onRemove: (item: WatchlistItemEntry) => void;
  /** Item id whose removal is in flight (its button is disabled). */
  removingId?: string;
};

export function WatchlistTable({ watchlistName, rows, onRemove, removingId }: WatchlistTableProps) {
  const columns: DataTableColumn<WatchlistRow>[] = [
    { key: "symbol", header: "Symbol", cell: (r) => <SymbolCell item={r.item} /> },
    {
      key: "last",
      header: "Last",
      numeric: true,
      cell: (r) => <PriceOrDash value={r.snapshot?.last_trade?.price} />,
    },
    {
      key: "chg",
      header: "Chg",
      numeric: true,
      cell: (r) =>
        r.snapshot?.session.change ? (
          <Change value={r.snapshot.session.change} format="price" />
        ) : (
          DASH
        ),
    },
    {
      key: "chgPct",
      header: "Chg %",
      numeric: true,
      cell: (r) => <PctChange value={r.snapshot?.session.change_percent} />,
    },
    {
      key: "bid",
      header: "Bid",
      numeric: true,
      cell: (r) => <PriceOrDash value={r.snapshot?.last_quote?.bid} />,
    },
    {
      key: "ask",
      header: "Ask",
      numeric: true,
      cell: (r) => <PriceOrDash value={r.snapshot?.last_quote?.ask} />,
    },
    { key: "volume", header: "Volume", numeric: true, cell: (r) => volume(r.snapshot) },
    {
      key: "actions",
      header: "Actions",
      headerHidden: true,
      width: "170px",
      cell: (r) => {
        const symbol = rowSymbol(r.item);
        return (
          <div className="flex justify-end gap-2">
            <Button
              size="sm"
              disabled
              title="Order ticket arrives in Phase 3"
              aria-label={`Trade ${symbol}`}
            >
              Trade
            </Button>
            <Button
              size="sm"
              variant="ghost"
              disabled={removingId === r.item.id}
              aria-label={`Remove ${symbol}`}
              onClick={() => onRemove(r.item)}
            >
              Remove
            </Button>
          </div>
        );
      },
    },
  ];

  return (
    <DataTable
      columns={columns}
      rows={rows}
      rowKey={(r) => r.item.id}
      density="comfortable"
      caption={`Watchlist ${watchlistName}`}
    />
  );
}
