import { Fragment, useContext, type KeyboardEvent, type ReactNode } from "react";
import { cx } from "./cx";
import { DensityContext, effectiveDensity, type DataTableDensity } from "./density";

export type { DataTableDensity };

export type DataTableColumn<T> = {
  /** Stable column key (React key). */
  key: string;
  /** Column header (11 / 600 caps, `--muted`). */
  header: ReactNode;
  /** Cell renderer. */
  cell: (row: T) => ReactNode;
  /** Numeric column: right-aligned, mono, tabular figures (UI_SPEC §2). */
  numeric?: boolean;
  /** Optional CSS width, e.g. "120px" or "20%". */
  width?: string;
  /** Visually hidden header text, for action columns. */
  headerHidden?: boolean;
  /** Sortable column's current order, set as `aria-sort` on its header. */
  sort?: "ascending" | "descending" | "none";
};

export type DataTableProps<T> = {
  columns: readonly DataTableColumn<T>[];
  rows: readonly T[];
  rowKey: (row: T) => string;
  /** Makes rows clickable and keyboard-activatable (Enter / Space). */
  onRowClick?: (row: T) => void;
  /**
   * compact 36 px rows, comfortable 44 px (rows with action buttons). The user's Settings
   * density (`DensityContext`) applies on top: "comfortable" there makes every table
   * comfortable; a table that asks for comfortable always gets it.
   */
  density?: DataTableDensity;
  /** Table caption, visually hidden (e.g. "Positions", UI_SPEC §9). */
  caption?: string;
  /** Max height of the scroll box; the header sticks while rows scroll. */
  maxHeight?: string;
  /** Accessible label for a row (used when rows are clickable). */
  rowLabel?: (row: T) => string;
  /** Extra classes for a row, e.g. a highlight; replaces the zebra background when set. */
  rowClassName?: (row: T) => string | undefined;
  /** Content for a full-width row under a row (not clickable); null for none. */
  belowRow?: (row: T) => ReactNode;
  className?: string;
};

/**
 * UI_SPEC §7 DataTable: real `<table>` with `<th scope="col">`, sticky header, zebra rows,
 * right-aligned numeric columns, inside a horizontally scrolling box.
 */
export function DataTable<T>({
  columns,
  rows,
  rowKey,
  onRowClick,
  density: requested,
  caption,
  maxHeight,
  rowLabel,
  rowClassName,
  belowRow,
  className,
}: DataTableProps<T>) {
  const density = effectiveDensity(useContext(DensityContext), requested);
  const rowHeight = density === "compact" ? "h-9" : "h-11";

  function handleKeyDown(e: KeyboardEvent<HTMLTableRowElement>, row: T) {
    if (!onRowClick) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onRowClick(row);
    }
  }

  return (
    <div
      className={cx("w-full overflow-x-auto", maxHeight && "overflow-y-auto", className)}
      style={maxHeight ? { maxHeight } : undefined}
    >
      <table className="w-full border-collapse text-[13px]" data-density={density}>
        {caption && <caption className="sr-only">{caption}</caption>}
        <thead>
          <tr>
            {columns.map((c) => (
              <th
                key={c.key}
                scope="col"
                aria-sort={c.sort}
                style={c.width ? { width: c.width } : undefined}
                className={cx(
                  "sticky top-0 z-10 h-8 border-b border-line bg-s1 px-3 text-[11px] font-semibold tracking-[0.06em] whitespace-nowrap text-muted uppercase",
                  c.numeric ? "text-right" : "text-left",
                )}
              >
                {c.headerHidden ? <span className="sr-only">{c.header}</span> : c.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => {
            const extra = rowClassName?.(row);
            const below = belowRow?.(row) ?? null;
            return (
              <Fragment key={rowKey(row)}>
                <tr
                  tabIndex={onRowClick ? 0 : undefined}
                  aria-label={onRowClick && rowLabel ? rowLabel(row) : undefined}
                  onClick={onRowClick ? () => onRowClick(row) : undefined}
                  onKeyDown={onRowClick ? (e) => handleKeyDown(e, row) : undefined}
                  className={cx(
                    rowHeight,
                    "border-b border-line-soft",
                    extra ?? "odd:bg-s1 even:bg-row-alt",
                    onRowClick &&
                      "cursor-pointer transition-colors duration-150 ease-out hover:bg-s2 focus-visible:-outline-offset-2",
                  )}
                >
                  {columns.map((c) => (
                    <td
                      key={c.key}
                      className={cx(
                        "px-3 whitespace-nowrap text-text",
                        c.numeric && "text-right font-num tabular-nums",
                      )}
                    >
                      {c.cell(row)}
                    </td>
                  ))}
                </tr>
                {below !== null && (
                  <tr className="border-b border-line-soft bg-s1">
                    <td colSpan={columns.length} className="px-3 py-2 text-text">
                      {below}
                    </td>
                  </tr>
                )}
              </Fragment>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}
