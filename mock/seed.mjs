// Seed data for the local stateful mock server (docs/TESTING.md §4).
// All decimal money/quantity fields are strings matching the ClearStreet OpenAPI schema
// and Rust models under src-tauri/src/clearstreet/models/.

import { makeMarketEtfInstruments, makeMarketEtfSnapshots } from "./markets.mjs";
import { createOmniSeed } from "./omni.mjs";

export const INSTRUMENT_IDS = {
  AAPL: "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8",
  XLE: "b2b3b4b5-c2c3-d2d3-e2e3-e4e5e6e7e8e9",
  TSLA: "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab",
  // Exact 21-char padded OSI symbol: "TSLA  270115C00250000" (never trim).
  TSLA_CALL: "e5e6e7e8-f5f6-a5a6-b5b6-b7b8b9babcbe",
  GME: "c3c4c5c6-d3d4-e3e4-f3f4-f5f6f7f8f9fa",
  NOSH: "f6f7f8f9-a6a7-b6b7-c6c7-c8c9cacbcccd",
  PROH: "1718191a-2728-3738-4748-494a4b4c4d4e",
};

export const TSLA_CALL_OSI = "TSLA  270115C00250000";

function makeAccounts() {
  return [
    {
      id: 19816,
      account_holder_entity_id: 987654321,
      account_holder_entity_kind: "NATURAL_PERSON",
      full_name: "Primary Margin Account",
      short_name: "MARGIN-01",
      open_date: "2023-01-15",
      options_level: 3,
      status: "ACTIVE",
      subtype: "MARGIN",
      type: "CUSTOMER",
    },
    {
      id: 22070,
      account_holder_entity_id: 987654321,
      account_holder_entity_kind: "NATURAL_PERSON",
      full_name: "Cash Account",
      short_name: "CASH-01",
      open_date: "2024-03-10",
      options_level: 1,
      status: "ACTIVE",
      subtype: "CASH",
      type: "CUSTOMER",
    },
  ];
}

function makeBalances() {
  return {
    19816: {
      account_id: 19816,
      buying_power: "180000.00",
      currency: "USD",
      current_session: "intraday",
      daily_change: "274.40",
      daily_pnl: "274.40",
      daily_realized_pnl: "0.00",
      daily_unrealized_pnl: "274.40",
      equity: "125000.00",
      long_market_value: "26014.40",
      margin_details: {
        initial_margin_excess: "90000.00",
        initial_margin_requirement: "14847.20",
        intraday_details: {
          buying_power: "180000.00",
          multiplier: "2",
        },
        maintenance_margin_excess: "110152.80",
        maintenance_margin_requirement: "14847.20",
        overnight_details: {
          buying_power: "180000.00",
          multiplier: "2",
        },
        overnight_margin_excess: "95000.00",
        overnight_margin_requirement: "30000.00",
        top_contributors: [
          {
            initial_margin_requirement: "12607.20",
            maintenance_margin_requirement: "6303.60",
            market_value: "25214.40",
            overnight_margin_requirement: "12607.20",
            underlying_instrument_id: INSTRUMENT_IDS.AAPL,
          },
        ],
        usage: {
          total: "125000.00",
          used: "14847.20",
        },
      },
      margin_type: "REG_T",
      multiplier: "2",
      open_order_adjustment: "0.00",
      settled_cash: "102665.60",
      short_market_value: "3680.00",
      sma: {
        asof: "2026-12-04T15:30:00Z",
        value: "18500.00",
      },
      sod: {
        asof: "2026-12-04",
        buying_power: "179451.20",
        equity: "124725.60",
        long_market_value: "25742.00",
        maintenance_margin_excess: "109878.40",
        maintenance_margin_requirement: "14847.20",
        short_market_value: "3712.00",
        trade_cash: "102665.60",
      },
      trade_cash: "102665.60",
      unrealized_pnl: "1594.40",
      unsettled_credits: "0.00",
      unsettled_debits: "0.00",
      withdrawable_cash: "90000.00",
    },
    22070: {
      account_id: 22070,
      buying_power: "25000.00",
      currency: "USD",
      current_session: "intraday",
      daily_change: "0.00",
      daily_pnl: "0.00",
      daily_realized_pnl: "0.00",
      daily_unrealized_pnl: "0.00",
      equity: "25000.00",
      long_market_value: "0.00",
      margin_type: "NONE",
      open_order_adjustment: "0.00",
      settled_cash: "25000.00",
      short_market_value: "0.00",
      sod: {
        asof: "2026-12-04",
        buying_power: "25000.00",
        equity: "25000.00",
        long_market_value: "0.00",
        short_market_value: "0.00",
        trade_cash: "25000.00",
      },
      trade_cash: "25000.00",
      unrealized_pnl: "0.00",
      unsettled_credits: "0.00",
      unsettled_debits: "0.00",
      withdrawable_cash: "25000.00",
    },
  };
}

function makePositions() {
  return {
    19816: [
      {
        account_id: 19816,
        instrument_id: INSTRUMENT_IDS.AAPL,
        instrument_type: "COMMON_STOCK",
        symbol: "AAPL",
        position_type: "LONG",
        quantity: "120",
        available_quantity: "120",
        avg_price: "198.50",
        closing_price: "208.10",
        closing_price_date: "2026-12-03",
        cost_basis: "23820.00",
        daily_realized_pnl: "0.00",
        daily_unrealized_pnl: "242.40",
        daily_unrealized_pnl_pct: "0.9707",
        instrument_price: "210.12",
        market_value: "25214.40",
        unrealized_pnl: "1394.40",
        unrealized_pnl_pct: "5.8539",
      },
      {
        account_id: 19816,
        instrument_id: INSTRUMENT_IDS.XLE,
        instrument_type: "COMMON_STOCK",
        symbol: "XLE",
        position_type: "SHORT",
        quantity: "-40",
        available_quantity: "40",
        avg_price: "94.50",
        closing_price: "92.80",
        closing_price_date: "2026-12-03",
        cost_basis: "-3780.00",
        daily_realized_pnl: "0.00",
        daily_unrealized_pnl: "32.00",
        daily_unrealized_pnl_pct: "0.8621",
        instrument_price: "92.00",
        market_value: "-3680.00",
        unrealized_pnl: "100.00",
        unrealized_pnl_pct: "2.6455",
      },
      {
        account_id: 19816,
        instrument_id: INSTRUMENT_IDS.TSLA_CALL,
        instrument_type: "OPTION",
        symbol: TSLA_CALL_OSI,
        position_type: "LONG",
        quantity: "2",
        available_quantity: "2",
        avg_price: "3.50",
        closing_price: "3.85",
        closing_price_date: "2026-12-03",
        cost_basis: "700.00",
        daily_realized_pnl: "0.00",
        daily_unrealized_pnl: "30.00",
        daily_unrealized_pnl_pct: "3.8961",
        instrument_price: "4.00",
        market_value: "800.00",
        unrealized_pnl: "100.00",
        unrealized_pnl_pct: "14.2857",
        underlying_instrument_id: INSTRUMENT_IDS.TSLA,
        underlying_instrument_type: "COMMON_STOCK",
      },
    ],
    22070: [],
  };
}

function makeInstruments() {
  const defaultTickRules = [
    { start_price: "0.00", end_price: "1.00", tick_size: "0.0001" },
    { start_price: "1.00", end_price: null, tick_size: "0.01" },
  ];

  return [
    {
      id: INSTRUMENT_IDS.AAPL,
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
      long_margin_rate: "0.25",
      short_margin_rate: "0.30",
      previous_close: "208.10",
      tick_rules: defaultTickRules,
    },
    {
      id: INSTRUMENT_IDS.XLE,
      symbol: "XLE",
      name: "Energy Select Sector SPDR Fund",
      instrument_type: "COMMON_STOCK",
      venue: "ARCX",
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
      long_margin_rate: "0.25",
      short_margin_rate: "0.30",
      previous_close: "92.80",
      tick_rules: defaultTickRules,
    },
    {
      id: INSTRUMENT_IDS.TSLA,
      symbol: "TSLA",
      name: "Tesla, Inc.",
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
      long_margin_rate: "0.30",
      short_margin_rate: "0.35",
      previous_close: "244.50",
      tick_rules: defaultTickRules,
      options_expiry_dates: ["2027-01-15", "2027-02-19"],
    },
    {
      id: INSTRUMENT_IDS.TSLA_CALL,
      symbol: TSLA_CALL_OSI,
      name: "TSLA Jan 15 2027 250.00 Call",
      instrument_type: "OPTION",
      venue: "OPRA",
      country_of_issue: "US",
      currency: "USD",
      is_tradable: true,
      is_fractionable: false,
      is_marginable: false,
      is_liquidation_only: false,
      is_new_issue: false,
      is_ptp: false,
      is_threshold_security: false,
      is_short_prohibited: false,
      easy_to_borrow: false,
      shortable_attribute: "NOT_SHORTABLE",
      not_shortable_reasons: ["UNSUPPORTED_SECURITY"],
      previous_close: "3.85",
      tick_rules: [
        { start_price: "0.00", end_price: "3.00", tick_size: "0.01" },
        { start_price: "3.00", end_price: null, tick_size: "0.05" },
      ],
    },
    {
      id: INSTRUMENT_IDS.GME,
      symbol: "GME",
      name: "GameStop Corp.",
      instrument_type: "COMMON_STOCK",
      venue: "XNYS",
      country_of_issue: "US",
      currency: "USD",
      is_tradable: true,
      is_fractionable: false,
      is_marginable: true,
      is_liquidation_only: false,
      is_new_issue: false,
      is_ptp: false,
      is_threshold_security: true,
      is_short_prohibited: false,
      easy_to_borrow: false,
      shortable_attribute: "HARD_TO_BORROW",
      long_margin_rate: "0.50",
      short_margin_rate: "1.00",
      previous_close: "24.80",
      tick_rules: defaultTickRules,
    },
    {
      id: INSTRUMENT_IDS.NOSH,
      symbol: "NOSH",
      name: "Not Shortable Corp.",
      instrument_type: "COMMON_STOCK",
      venue: "XNAS",
      country_of_issue: "US",
      currency: "USD",
      is_tradable: true,
      is_fractionable: false,
      is_marginable: false,
      is_liquidation_only: false,
      is_new_issue: false,
      is_ptp: false,
      is_threshold_security: false,
      is_short_prohibited: false,
      easy_to_borrow: false,
      shortable_attribute: "NOT_SHORTABLE",
      not_shortable_reasons: ["INSUFFICIENT_LOCATE_INVENTORY"],
      previous_close: "12.40",
      tick_rules: defaultTickRules,
    },
    {
      id: INSTRUMENT_IDS.PROH,
      symbol: "PROH",
      name: "Short Prohibited Holdings Inc.",
      instrument_type: "COMMON_STOCK",
      venue: "XNYS",
      country_of_issue: "US",
      currency: "USD",
      is_tradable: true,
      is_fractionable: false,
      is_marginable: true,
      is_liquidation_only: false,
      is_new_issue: false,
      is_ptp: false,
      is_threshold_security: false,
      is_short_prohibited: true,
      easy_to_borrow: true,
      shortable_attribute: "EASY_TO_BORROW",
      long_margin_rate: "0.30",
      short_margin_rate: "0.30",
      previous_close: "45.00",
      tick_rules: defaultTickRules,
    },
  ];
}

function makeSnapshots() {
  return {
    [INSTRUMENT_IDS.AAPL]: {
      instrument_id: INSTRUMENT_IDS.AAPL,
      symbol: "AAPL",
      name: "Apple Inc.",
      cumulative_volume: 12345678,
      last_quote: {
        bid: "210.10",
        bid_size: 200,
        bid_venue: "XNAS",
        ask: "210.14",
        ask_size: 150,
        ask_venue: "XNAS",
        midpoint: "210.12",
      },
      last_trade: {
        price: "210.12",
        size: 100,
        venue: "XNAS",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "208.50",
        high: "211.30",
        low: "207.80",
        previous_close: "208.10",
        previous_close_unadjusted: "208.10",
        change: "2.02",
        change_percent: "0.9707",
        cumulative_volume: 12345678,
      },
      short_sale_restricted: false,
    },
    [INSTRUMENT_IDS.XLE]: {
      instrument_id: INSTRUMENT_IDS.XLE,
      symbol: "XLE",
      name: "Energy Select Sector SPDR Fund",
      cumulative_volume: 6543210,
      last_quote: {
        bid: "91.98",
        bid_size: 300,
        bid_venue: "ARCX",
        ask: "92.02",
        ask_size: 250,
        ask_venue: "ARCX",
        midpoint: "92.00",
      },
      last_trade: {
        price: "92.00",
        size: 200,
        venue: "ARCX",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "92.60",
        high: "93.10",
        low: "91.75",
        previous_close: "92.80",
        previous_close_unadjusted: "92.80",
        change: "-0.80",
        change_percent: "-0.8621",
        cumulative_volume: 6543210,
      },
      short_sale_restricted: false,
    },
    [INSTRUMENT_IDS.TSLA]: {
      instrument_id: INSTRUMENT_IDS.TSLA,
      symbol: "TSLA",
      name: "Tesla, Inc.",
      cumulative_volume: 28901234,
      last_quote: {
        bid: "247.45",
        bid_size: 100,
        bid_venue: "XNAS",
        ask: "247.55",
        ask_size: 120,
        ask_venue: "XNAS",
        midpoint: "247.50",
      },
      last_trade: {
        price: "247.50",
        size: 50,
        venue: "XNAS",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "245.00",
        high: "249.10",
        low: "243.80",
        previous_close: "244.50",
        previous_close_unadjusted: "244.50",
        change: "3.00",
        change_percent: "1.2270",
        cumulative_volume: 28901234,
      },
      short_sale_restricted: false,
    },
    [INSTRUMENT_IDS.TSLA_CALL]: {
      instrument_id: INSTRUMENT_IDS.TSLA_CALL,
      symbol: TSLA_CALL_OSI,
      name: "TSLA Jan 15 2027 250.00 Call",
      cumulative_volume: 420,
      open_interest: 1850,
      last_quote: {
        bid: "3.95",
        bid_size: 20,
        bid_venue: "OPRA",
        ask: "4.05",
        ask_size: 25,
        ask_venue: "OPRA",
        midpoint: "4.00",
      },
      last_trade: {
        price: "4.00",
        size: 5,
        venue: "OPRA",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "3.90",
        high: "4.15",
        low: "3.80",
        previous_close: "3.85",
        previous_close_unadjusted: "3.85",
        change: "0.15",
        change_percent: "3.8961",
        cumulative_volume: 420,
      },
      short_sale_restricted: null,
    },
    [INSTRUMENT_IDS.GME]: {
      instrument_id: INSTRUMENT_IDS.GME,
      symbol: "GME",
      name: "GameStop Corp.",
      cumulative_volume: 4100200,
      last_quote: {
        bid: "23.95",
        bid_size: 500,
        bid_venue: "XNYS",
        ask: "24.05",
        ask_size: 400,
        ask_venue: "XNYS",
        midpoint: "24.00",
      },
      last_trade: {
        price: "24.00",
        size: 100,
        venue: "XNYS",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "24.50",
        high: "24.90",
        low: "23.70",
        previous_close: "24.80",
        previous_close_unadjusted: "24.80",
        change: "-0.80",
        change_percent: "-3.2258",
        cumulative_volume: 4100200,
      },
      // Rule 201 active on GME to test short-sale restriction warnings.
      short_sale_restricted: true,
    },
    [INSTRUMENT_IDS.NOSH]: {
      instrument_id: INSTRUMENT_IDS.NOSH,
      symbol: "NOSH",
      name: "Not Shortable Corp.",
      cumulative_volume: 150000,
      last_quote: {
        bid: "12.35",
        bid_size: 100,
        bid_venue: "XNAS",
        ask: "12.45",
        ask_size: 100,
        ask_venue: "XNAS",
        midpoint: "12.40",
      },
      last_trade: {
        price: "12.40",
        size: 100,
        venue: "XNAS",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "12.40",
        high: "12.55",
        low: "12.25",
        previous_close: "12.40",
        previous_close_unadjusted: "12.40",
        change: "0.00",
        change_percent: "0.0000",
        cumulative_volume: 150000,
      },
      // Null SSR exercises the SAFETY.md rule that null must not be treated as clear to short.
      short_sale_restricted: null,
    },
    [INSTRUMENT_IDS.PROH]: {
      instrument_id: INSTRUMENT_IDS.PROH,
      symbol: "PROH",
      name: "Short Prohibited Holdings Inc.",
      cumulative_volume: 320000,
      last_quote: {
        bid: "45.10",
        bid_size: 100,
        bid_venue: "XNYS",
        ask: "45.20",
        ask_size: 100,
        ask_venue: "XNYS",
        midpoint: "45.15",
      },
      last_trade: {
        price: "45.15",
        size: 100,
        venue: "XNYS",
      },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: "45.00",
        high: "45.40",
        low: "44.90",
        previous_close: "45.00",
        previous_close_unadjusted: "45.00",
        change: "0.15",
        change_percent: "0.3333",
        cumulative_volume: 320000,
      },
      short_sale_restricted: false,
    },
  };
}

// ---- TSLA option chain (task P2-05) ----
// Two expiries (matching TSLA's `options_expiry_dates`) × five strikes × call/put. The
// 2027-01-15 250 call is the seeded TSLA_CALL instrument (same id and OSI symbol), so its
// existing snapshot is reused. Other contracts are not added to `instruments`, keeping
// search results unchanged.

export const TSLA_OPTION_EXPIRIES = ["2027-01-15", "2027-02-19"];
const TSLA_STRIKES = [230, 240, 250, 260, 270];
/** Call deltas per strike; put delta = call delta − 1. Strings, never floats. */
const TSLA_CALL_DELTAS = ["0.82", "0.66", "0.48", "0.31", "0.18"];
const TSLA_PUT_DELTAS = ["-0.18", "-0.34", "-0.52", "-0.69", "-0.82"];
/** Extrinsic value in cents per expiry. */
const TSLA_TIME_VALUE_CENTS = { "2027-01-15": 400, "2027-02-19": 750 };
const TSLA_LAST_CENTS = 24750; // matches the TSLA snapshot last price "247.50"

/** "TSLA  " + YYMMDD + C/P + strike × 1000 padded to 8 digits (exact 21-char OSI). */
export function tslaOsi(expiry, type, strike) {
  const yymmdd = expiry.slice(2).replaceAll("-", "");
  const strikeDigits = String(strike * 1000).padStart(8, "0");
  return `TSLA  ${yymmdd}${type === "CALL" ? "C" : "P"}${strikeDigits}`;
}

/** Integer cents → "12.34". */
function cents(n) {
  return `${Math.trunc(n / 100)}.${String(n % 100).padStart(2, "0")}`;
}

function tslaContractId(expiryIndex, strikeIndex, type) {
  const n = expiryIndex * 100 + strikeIndex * 2 + (type === "CALL" ? 0 : 1);
  return `7e5a0000-0000-4000-8000-${String(n).padStart(12, "0")}`;
}

function makeOptionChain() {
  const contracts = [];
  const snapshots = {};
  TSLA_OPTION_EXPIRIES.forEach((expiry, e) => {
    TSLA_STRIKES.forEach((strike, s) => {
      for (const type of ["CALL", "PUT"]) {
        const symbol = tslaOsi(expiry, type, strike);
        const id = symbol === TSLA_CALL_OSI ? INSTRUMENT_IDS.TSLA_CALL : tslaContractId(e, s, type);
        const openInterest = 500 + (e * 5 + s) * 137 + (type === "PUT" ? 61 : 0);
        contracts.push({
          id,
          symbol,
          currency: "USD",
          exchange: "BATO",
          expiry,
          contract_type: type,
          strike_price: `${strike}.00`,
          multiplier: "100",
          exercise_style: "AMERICAN",
          listing_type: "STANDARD",
          is_liquidation_only: false,
          is_marginable: false,
          is_tradable: true,
          is_settle_on_open: false,
          open_interest: openInterest,
          underlying_instrument_id: INSTRUMENT_IDS.TSLA,
          underlying_instrument_type: "COMMON_STOCK",
        });
        const strikeCents = strike * 100;
        const intrinsic =
          type === "CALL"
            ? Math.max(0, TSLA_LAST_CENTS - strikeCents)
            : Math.max(0, strikeCents - TSLA_LAST_CENTS);
        const mid = intrinsic + TSLA_TIME_VALUE_CENTS[expiry];
        snapshots[id] = {
          instrument_id: id,
          symbol,
          cumulative_volume: 40 + s * 15,
          open_interest: openInterest,
          last_quote: {
            bid: cents(mid - 5),
            bid_size: 10 + s,
            bid_venue: "OPRA",
            ask: cents(mid + 5),
            ask_size: 12 + s,
            ask_venue: "OPRA",
            midpoint: cents(mid),
          },
          last_trade: { price: cents(mid), size: 2, venue: "OPRA" },
          greeks: {
            theo_price: cents(mid),
            iv: "0",
            delta: type === "CALL" ? TSLA_CALL_DELTAS[s] : TSLA_PUT_DELTAS[s],
            gamma: "0.0150",
            theta: "-0.0800",
            vega: "0.3100",
            rho: "0.1200",
            timestamp: "2026-12-04T21:00:00Z",
          },
          session: {
            ohlv_applicable: true,
            ohlv_date: "2026-12-04",
            previous_close: cents(mid),
            previous_close_unadjusted: cents(mid),
            change: "0.00",
            change_percent: "0.0000",
            cumulative_volume: 40 + s * 15,
          },
          short_sale_restricted: null,
        };
      }
    });
  });
  return { contracts, snapshots };
}

/** Returns a fresh mutable copy of the initial mock state (used at startup and /__mock/reset). */
/** Seeded watchlist ids (stateful routes in stateful.mjs; P2-04). */
export const WATCHLIST_IDS = {
  CORE: "9a1b2c3d-4e5f-4a6b-8c7d-0e1f2a3b4c5d",
};

// Server-side watchlists. Items store `instrument_id`; the mock resolves the full
// instrument when serving GET /v1/watchlists/{id}.
function makeWatchlists() {
  return [
    {
      id: WATCHLIST_IDS.CORE,
      name: "Core",
      created_at: "2026-11-02T14:30:00Z",
      items: [
        {
          id: "0b1c2d3e-4f50-4a61-9b72-c3d4e5f60718",
          added_at: "2026-11-02T14:31:00Z",
          added_price: "205.10",
          instrument_id: INSTRUMENT_IDS.AAPL,
        },
        {
          id: "1c2d3e4f-5061-4b72-8c83-d4e5f6071829",
          added_at: "2026-11-02T14:32:00Z",
          added_price: "90.25",
          instrument_id: INSTRUMENT_IDS.XLE,
        },
        {
          id: "2d3e4f50-6172-4c83-9d94-e5f60718293a",
          added_at: "2026-11-02T14:33:00Z",
          added_price: null,
          instrument_id: INSTRUMENT_IDS.TSLA,
        },
        {
          id: "3e4f5061-7283-4d94-8ea5-f60718293a4b",
          added_at: "2026-11-02T14:34:00Z",
          added_price: "3.80",
          instrument_id: INSTRUMENT_IDS.TSLA_CALL,
        },
      ],
    },
  ];
}

/**
 * Cached locate borrow rates (GET /v1/locates/rates/{id}), keyed by instrument id. As in
 * the spec, `rate` is a decimal fraction ("0.0030" = 0.30 %). Instruments without an entry
 * answer 404 ("no rate cached"), e.g. NOSH, PROH and the option contract.
 */
function makeBorrowRates() {
  const asOf = "2026-12-09T14:00:00Z";
  const rate = (id, r) => ({ instrument_id: id, rate: r, as_of: asOf });
  return {
    [INSTRUMENT_IDS.AAPL]: rate(INSTRUMENT_IDS.AAPL, "0.0025"),
    [INSTRUMENT_IDS.XLE]: rate(INSTRUMENT_IDS.XLE, "0.0030"),
    [INSTRUMENT_IDS.TSLA]: rate(INSTRUMENT_IDS.TSLA, "0.0040"),
    [INSTRUMENT_IDS.GME]: rate(INSTRUMENT_IDS.GME, "0.4500"),
  };
}

// An OTC-listed common stock (venue OTCM) for the Guided N-1 check (N3-06 smoke): found by
// `/v1/instruments/{id or symbol}` only, like the index ETFs (not in lists, search or the
// screener universe; no snapshot).
export const OTC_INSTRUMENT = {
  id: "0c0c0000-0000-4000-8000-00000000000c",
  symbol: "OTCX",
  name: "Mock OTC Holdings",
  instrument_type: "COMMON_STOCK",
  venue: "OTCM",
  country_of_issue: "US",
  currency: "USD",
  is_tradable: true,
  is_fractionable: false,
  is_marginable: false,
  is_liquidation_only: false,
  is_new_issue: false,
  is_ptp: false,
  is_threshold_security: false,
  is_short_prohibited: false,
  easy_to_borrow: false,
  shortable_attribute: "NOT_SHORTABLE",
  previous_close: "2.50",
  tick_rules: [
    { start_price: "0.00", end_price: "1.00", tick_size: "0.0001" },
    { start_price: "1.00", end_price: null, tick_size: "0.01" },
  ],
};

export function createSeedState() {
  const chain = makeOptionChain();
  const accounts = makeAccounts();
  return {
    watchlists: makeWatchlists(),
    keyExpired: false,
    accounts,
    balances: makeBalances(),
    positions: makePositions(),
    instruments: makeInstruments(),
    // Index ETFs for the Markets screen (P8-01) and the OTC stock (N3-06): kept apart so
    // the screener universe and instrument lists stay as they were;
    // `/v1/instruments/{id or symbol}` finds them.
    marketInstruments: [...makeMarketEtfInstruments(), { ...OTC_INSTRUMENT }],
    // Seeded snapshots win over generated chain snapshots (keeps the TSLA_CALL quote).
    snapshots: { ...chain.snapshots, ...makeSnapshots(), ...makeMarketEtfSnapshots() },
    optionContracts: chain.contracts,
    borrowRates: makeBorrowRates(),
    // Stateful trading data (task P3-01): every account starts with none.
    orders: [],
    executions: [],
    instructions: [],
    // Omni AI (Phase 4): no threads; Omni not yet enabled for any account.
    omni: createOmniSeed(accounts.map((a) => a.id)),
  };
}
