// The starter ideas (docs/UI_SPEC.md §10.4) as screener filters. ClearStreet's catalog decides
// which fields exist, so every filter is checked against it: a filter it can't run is left
// out together with its "why" line, and the card says so.
import type {
  ScreenerFieldRef,
  ScreenerFilter,
  ScreenerSearchRequest,
  ScreenerSort,
} from "../../lib/types";
import { loadScreener, type CatalogInfo } from "../screener/model";

/** A filter and the line that says what it does. */
export type PlainFilter = { filter: ScreenerFilter; line: string };

type IdeaSpec = {
  id: string;
  title: string;
  /** The filter the title promises. */
  promise: PlainFilter;
  others: PlainFilter[];
  /** Without `promise`: an honest title, and what the list can't check. */
  without: { title: string; note: string };
};

const than = (name: string, op: string, value: string, period?: string): ScreenerFilter => ({
  left: period ? { name, period } : { name },
  op: { name: op },
  right: [{ value }],
});

const PROFITABLE = than("earnings_per_share", "GREATER_THAN", "0", "TRAILING_TWELVE_MONTHS");
const LARGE = than("market_cap", "GREATER_THAN", "10000000000");

const IDEAS: readonly IdeaSpec[] = [
  {
    id: "dividend",
    title: "Dividend payers",
    promise: {
      filter: than("dividend_yield", "GREATER_THAN", "0"),
      line: "Pays a dividend",
    },
    others: [
      { filter: PROFITABLE, line: "Profitable for the last 12 months" },
      { filter: LARGE, line: "Large company" },
    ],
    without: {
      title: "Large, profitable companies",
      note: "ClearStreet's search can't check for dividends, so this list can include companies that don't pay one.",
    },
  },
  {
    id: "steady",
    title: "Large, steady companies",
    promise: { filter: than("beta", "LESS_THAN", "1"), line: "Lower price swings than the market" },
    others: [
      { filter: LARGE, line: "Market value over $10 billion" },
      { filter: PROFITABLE, line: "Profitable" },
    ],
    without: {
      title: "Large companies",
      note: "ClearStreet's search can't check price swings, so this list can include companies whose price moves a lot.",
    },
  },
];

export type Idea = {
  id: string;
  title: string;
  /** Exactly the filters that run. Empty when none can. */
  filters: PlainFilter[];
  note: string | null;
};

const usable = (info: CatalogInfo) => (f: PlainFilter) =>
  loadScreener({ filters: [f.filter] }, info).rows.length === 1;

export function starterIdeas(info: CatalogInfo): Idea[] {
  return IDEAS.map((idea) => {
    const ok = usable(info);
    const others = idea.others.filter(ok);
    return ok(idea.promise)
      ? { id: idea.id, title: idea.title, filters: [idea.promise, ...others], note: null }
      : { id: idea.id, title: idea.without.title, filters: others, note: idea.without.note };
  });
}

export const PAGE_SIZE = 50;
const COLUMNS = ["symbol", "name", "sector", "price", "market_cap"];
const LARGEST_FIRST: ScreenerSort[] = [{ field: { name: "market_cap" }, direction: "DESC" }];

/** One page with the columns the results table needs; largest first unless asked otherwise. */
export function searchRequest(
  filters: readonly PlainFilter[],
  sorts: ScreenerSort[],
  info: CatalogInfo,
): ScreenerSearchRequest {
  const columns: ScreenerFieldRef[] = COLUMNS.filter((name) => info.byName.has(name)).map(
    (name) => ({ name }),
  );
  return {
    filters: filters.map((f) => f.filter),
    sorts: sorts.length > 0 ? sorts : info.byName.has("market_cap") ? LARGEST_FIRST : [],
    columns,
    page_size: PAGE_SIZE,
  };
}
