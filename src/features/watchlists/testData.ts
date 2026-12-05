// Shared fixtures for the watchlist tests (not imported by app code).
import type {
  Instrument,
  MarketDataSnapshot,
  WatchlistDetail,
  WatchlistEntry,
  WatchlistItemEntry,
} from "../../lib/types";

export const AAPL_ID = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
export const TSLA_CALL_ID = "e5e6e7e8-f5f6-a5a6-b5b6-b7b8b9babcbe";
export const TSLA_CALL_OSI = "TSLA  270115C00250000";

export function instrument(overrides: Partial<Instrument> = {}): Instrument {
  return {
    id: AAPL_ID,
    symbol: "AAPL",
    name: "Apple Inc.",
    instrument_type: "COMMON_STOCK",
    venue: "XNAS",
    country_of_issue: "US",
    currency: "USD",
    is_tradable: true,
    is_fractionable: true,
    is_marginable: true,
    is_liquidation_only: false,
    is_new_issue: false,
    is_ptp: false,
    is_threshold_security: false,
    is_short_prohibited: false,
    easy_to_borrow: true,
    shortable_attribute: "EASY_TO_BORROW",
    previous_close: "208.10",
    tick_rules: [],
    ...overrides,
  };
}

export const ENTRIES: WatchlistEntry[] = [
  { id: "w1", name: "Tech", created_at: "2026-01-01T00:00:00Z" },
  { id: "w2", name: "Energy", created_at: "2026-01-02T00:00:00Z" },
];

export function item(
  id: string,
  inst: Instrument | null,
  overrides: Partial<WatchlistItemEntry> = {},
): WatchlistItemEntry {
  return {
    id,
    added_at: "2026-01-03T00:00:00Z",
    added_price: null,
    instrument: inst,
    ...overrides,
  };
}

export const AAPL_ITEM = item("i1", instrument());
export const OSI_ITEM = item(
  "i2",
  instrument({
    id: TSLA_CALL_ID,
    symbol: TSLA_CALL_OSI,
    name: "TSLA Jan 2027 250 Call",
    instrument_type: "OPTION",
  }),
);

export function detail(overrides: Partial<WatchlistDetail> = {}): WatchlistDetail {
  return { ...ENTRIES[0], items: [AAPL_ITEM, OSI_ITEM], ...overrides };
}

export function snap(instrumentId: string, last: string, pct: string): MarketDataSnapshot {
  return {
    instrument_id: instrumentId,
    symbol: instrumentId,
    session: {
      ohlv_applicable: true,
      change: "2.04",
      change_percent: pct,
      cumulative_volume: 51234567,
    },
    last_quote: { bid: "212.40", bid_size: 3, ask: "212.52", ask_size: 5 },
    last_trade: { price: last, size: 100 },
    short_sale_restricted: false,
  };
}
