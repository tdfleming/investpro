// Screener fixtures for tests: a catalog shaped like the spec's (and the mock's).
import type { ScreenerCatalog, ScreenerColumn, ScreenerEntry, ScreenerPage } from "../../lib/types";

export const AAPL_ID = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
export const GME_ID = "c3c4c5c6-d3d4-e3e4-f3f4-f5f6f7f8f9fa";
export const SAVED_ID = "5c7f1a52-9a3e-4c1b-8f2d-6e0b9d4a7c31";

export const CATALOG: ScreenerCatalog = {
  default_response_fields: ["symbol", "price", "market_cap"],
  enums: {
    builtin_variable: ["today", "start_of_year"],
    operator_arg: ["CASE_INSENSITIVE"],
  },
  fields: {
    name: [
      "symbol",
      "sector",
      "price",
      "market_cap",
      "volume",
      "change_pct",
      "earnings_per_share",
      "consensus_rating",
      "next_earnings_date",
    ],
    display_name: [
      "Symbol",
      "Sector",
      "Price",
      "Market Cap",
      "Volume",
      "Change (Lookback) %",
      "Earnings Per Share",
      "Consensus Rating",
      "Next Earnings Date",
    ],
    description: ["Trading symbol", "GICS sector", "", "Market cap in USD", "", "", "", "", ""],
    kind: [0, 0, 1, 1, 2, 3, 4, 5, 6],
  },
  kinds: [
    {
      category: "PROFILE",
      format: "NONE",
      value_type: "STRING",
      combinations: [{}],
      default_combination: {},
    },
    {
      category: "MARKET_DATA",
      format: "CURRENCY",
      value_type: "DECIMAL",
      combinations: [{}],
      default_combination: {},
    },
    {
      category: "MARKET_DATA",
      format: "COUNT",
      value_type: "INTEGER",
      combinations: [{}],
      default_combination: {},
    },
    {
      category: "MARKET_DATA",
      format: "PERCENT",
      value_type: "DECIMAL",
      combinations: [{ lookback: "ONE_DAY" }, { lookback: "ONE_WEEK" }],
      default_combination: { lookback: "ONE_DAY" },
    },
    {
      category: "FINANCIALS",
      format: "CURRENCY",
      value_type: "DECIMAL",
      combinations: [{ period: "QUARTER" }, { period: "TRAILING_TWELVE_MONTHS" }],
      default_combination: { period: "TRAILING_TWELVE_MONTHS" },
    },
    {
      category: "ANALYST",
      format: "NONE",
      value_type: "ANALYST_RATING",
      combinations: [{}],
      default_combination: {},
    },
    {
      category: "EVENTS",
      format: "NONE",
      value_type: "DATE",
      combinations: [{}],
      default_combination: {},
    },
  ],
  operators_by_value_type: {
    DECIMAL: ["GREATER_OR_EQUAL", "LESS_THAN", "EQUAL", "BETWEEN", "IS_NULL"],
    INTEGER: ["GREATER_OR_EQUAL", "LESS_THAN"],
    STRING: ["EQUAL", "ONE_OF", "CONTAINS", "IS_NULL"],
    ANALYST_RATING: ["EQUAL", "ONE_OF"],
    DATE: ["GREATER_OR_EQUAL", "LESS_THAN", "BETWEEN"],
  },
  suffixes: { QUARTER: "q", TRAILING_TWELVE_MONTHS: "ttm", ONE_WEEK: "1w" },
  variables: [{ name: "today", resolves_to: "DATE", description: "Today" }],
};

const col = (
  name: string,
  field: ScreenerColumn["field"],
  value: string | null,
  type?: string,
): ScreenerColumn => ({ name, field, value, ...(type ? { type } : {}) });

export function row(id: string, symbol: string, price: string, cap: string): ScreenerColumn[] {
  return [
    col("Instrument ID", { name: "instrument_id" }, id),
    col("Symbol", { name: "symbol", value_type: "STRING" }, symbol),
    col("Price", { name: "price", value_type: "DECIMAL" }, price, "CURR_USD"),
    col("Market Cap", { name: "market_cap", value_type: "DECIMAL" }, cap, "CURR_USD"),
  ];
}

export const PAGE: ScreenerPage = {
  rows: [
    row(AAPL_ID, "AAPL", "210.12", "3150000000000"),
    row(GME_ID, "GME", "24.00", "11000000000"),
  ],
  totalItems: 2,
};

export const SAVED: ScreenerEntry = {
  id: SAVED_ID,
  name: "Over $10B",
  filters: [
    {
      left: { name: "market_cap" },
      op: { name: "GREATER_OR_EQUAL" },
      right: [{ value: "10000000000" }],
    },
  ],
  sorts: [{ field: { name: "market_cap" }, direction: "DESC" }],
  shared: false,
  created_at: "2026-12-01T14:30:00Z",
  updated_at: "2026-12-01T14:30:00Z",
};
