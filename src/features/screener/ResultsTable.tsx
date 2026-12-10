// Screener results (UI_SPEC §5.6): columns come from the response; the always-prepended
// `instrument_id` column is hidden and used for the row link. Headers sort (re-run).
import { useNavigate } from "react-router-dom";
import { DataTable, type DataTableColumn } from "../../components";
import { TriangleDownIcon, TriangleUpIcon } from "../../components/icons";
import type { ScreenerColumn, ScreenerSort } from "../../lib/types";
import { columnKey, formatCell, isNumericColumn } from "./cellFormat";

export type ResultRow = {
  instrumentId: string | null;
  symbol: string | null;
  cells: ScreenerColumn[];
};

/** Splits a raw row into its instrument id, symbol and the visible cells. */
export function toResultRow(row: ScreenerColumn[]): ResultRow {
  const idCol = row.find((c) => c.field.name === "instrument_id");
  const symCol = row.find((c) => c.field.name === "symbol");
  return {
    instrumentId: idCol?.value ?? null,
    symbol: symCol?.value ?? null,
    cells: row.filter((c) => c.field.name !== "instrument_id"),
  };
}

/**
 * React keys for a page of rows, unique even when the API repeats an instrument (or sends
 * rows without one): the instrument id (else the cell values), plus `#2`, `#3`… for repeats.
 */
export function resultRowKeys(rows: readonly ResultRow[]): Map<ResultRow, string> {
  const keys = new Map<ResultRow, string>();
  const seen = new Map<string, number>();
  for (const r of rows) {
    const base = r.instrumentId ?? JSON.stringify(r.cells.map((c) => c.value));
    const n = (seen.get(base) ?? 0) + 1;
    seen.set(base, n);
    keys.set(r, n === 1 ? base : `${base}#${n}`);
  }
  return keys;
}

export type ResultsTableProps = {
  rows: readonly ResultRow[];
  sorts: readonly ScreenerSort[];
  onSort: (field: ScreenerColumn["field"], direction: "ASC" | "DESC") => void;
  sortDisabled?: boolean;
};

function sameField(a: ScreenerColumn["field"], b: ScreenerColumn["field"]): boolean {
  return (
    a.name === b.name &&
    (a.period ?? null) === (b.period ?? null) &&
    (a.lookback ?? null) === (b.lookback ?? null)
  );
}

export function ResultsTable({ rows, sorts, onSort, sortDisabled }: ResultsTableProps) {
  const navigate = useNavigate();
  const header = rows[0]?.cells ?? [];
  const primary = sorts[0];

  const columns: DataTableColumn<ResultRow>[] = header.map((h) => {
    const key = columnKey(h);
    const active = primary && sameField(primary.field, h.field);
    const dir = active ? (primary.direction ?? "DESC") : null;
    const next: "ASC" | "DESC" = dir === "DESC" ? "ASC" : "DESC";
    const isSymbol = h.field.name === "symbol";
    return {
      key,
      numeric: isNumericColumn(h),
      sort: dir === "ASC" ? "ascending" : dir === "DESC" ? "descending" : "none",
      header: (
        <button
          type="button"
          disabled={sortDisabled}
          className="inline-flex items-center gap-1 uppercase hover:text-text disabled:cursor-not-allowed"
          aria-label={`${h.name}: sort ${next === "ASC" ? "ascending" : "descending"}${
            dir ? ` (now ${dir === "ASC" ? "ascending" : "descending"})` : ""
          }`}
          onClick={() =>
            onSort({ name: h.field.name, period: h.field.period, lookback: h.field.lookback }, next)
          }
        >
          {h.name}
          {dir === "ASC" && <TriangleUpIcon size={12} />}
          {dir === "DESC" && <TriangleDownIcon size={12} />}
        </button>
      ),
      cell: (row) => {
        const c = row.cells.find((x) => columnKey(x) === key);
        if (!c) return "—";
        const text = formatCell(c);
        // Symbols exactly as given (OSI keeps its spaces): mono + white-space: pre.
        return isSymbol ? (
          <span className="font-num font-semibold whitespace-pre">{text}</span>
        ) : (
          text
        );
      },
    };
  });

  const keys = resultRowKeys(rows);

  return (
    <DataTable
      caption="Screener results"
      columns={columns}
      rows={rows}
      rowKey={(r) => keys.get(r) ?? ""}
      onRowClick={(r) => {
        if (r.instrumentId) navigate(`/instrument/${encodeURIComponent(r.instrumentId)}`);
      }}
      rowLabel={(r) => `Open ${r.symbol ?? "instrument"}`}
      maxHeight="560px"
    />
  );
}
