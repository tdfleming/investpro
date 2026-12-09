// Expiring option positions for the stateful mock (tasks P6-04 / P6-05 smoke tests).
//
// `POST /__mock/expiring-option` `{ "strike": "245.00", "type": "CALL" | "PUT",
// "quantity": "1", "expiry"?: "YYYY-MM-DD" }` adds a TSLA option contract that expires on
// `expiry` (default: today's New York date) to the instruments and the option chain, and a
// LONG position of `quantity` contracts in account 19816. TSLA's seeded last price is
// 247.50, so a 245 call is ITM and a 250 call is near the money (1 %). The OSI symbol is
// the exact 21-char form ("TSLA  261209C00245000"); nothing is trimmed. Decimal strings
// only: strike and quantity are validated as text, never parsed to floats.

import { INSTRUMENT_IDS } from "./seed.mjs";

const STRIKE_RE = /^\d{1,5}(?:\.\d{1,3})?$/;
const QTY_RE = /^[1-9]\d{0,4}$/;
const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;

/** Today's date in America/New_York as YYYY-MM-DD. */
export function newYorkToday(now = new Date()) {
  return new Intl.DateTimeFormat("en-CA", {
    timeZone: "America/New_York",
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  }).format(now);
}

/** "245.5" → "00245500" (strike × 1000, 8 digits; string maths only, no floats). */
function strikeDigits(strike) {
  const [int, frac = ""] = strike.split(".");
  return `${int}${frac.padEnd(3, "0")}`.replace(/^0+(?=\d)/, "").padStart(8, "0");
}

/** "TSLA  " + YYMMDD + C/P + 8-digit strike (exact 21-char OSI). */
function osi(expiry, type, strike) {
  const yymmdd = expiry.slice(2).replaceAll("-", "");
  return `TSLA  ${yymmdd}${type === "CALL" ? "C" : "P"}${strikeDigits(strike)}`;
}

function contractId(n) {
  return `8e5a0000-0000-4000-8000-${String(n).padStart(12, "0")}`;
}

/**
 * Adds the contract and the position. Returns `{ status, data }` or `{ status, error }`.
 * Adding the same contract again increases the position.
 */
export function addExpiringOption(state, body, now = new Date()) {
  const strike = body?.strike;
  const type = body?.type ?? "CALL";
  const quantity = body?.quantity ?? "1";
  const expiry = body?.expiry ?? newYorkToday(now);
  if (typeof strike !== "string" || !STRIKE_RE.test(strike)) {
    return { status: 400, error: 'strike must be a decimal string, e.g. "245.00".' };
  }
  if (type !== "CALL" && type !== "PUT") {
    return { status: 400, error: 'type must be "CALL" or "PUT".' };
  }
  if (typeof quantity !== "string" || !QTY_RE.test(quantity)) {
    return { status: 400, error: 'quantity must be a whole number string, e.g. "1".' };
  }
  if (typeof expiry !== "string" || !DATE_RE.test(expiry)) {
    return { status: 400, error: "expiry must be YYYY-MM-DD." };
  }
  const symbol = osi(expiry, type, strike);
  let contract = state.optionContracts.find((c) => c.symbol === symbol);
  if (!contract) {
    const id = contractId(state.optionContracts.length + 1);
    contract = {
      id,
      symbol,
      currency: "USD",
      exchange: "BATO",
      expiry,
      contract_type: type,
      strike_price: strike,
      multiplier: "100",
      exercise_style: "AMERICAN",
      listing_type: "STANDARD",
      is_liquidation_only: false,
      is_marginable: false,
      is_tradable: true,
      is_settle_on_open: false,
      open_interest: 100,
      underlying_instrument_id: INSTRUMENT_IDS.TSLA,
      underlying_instrument_type: "COMMON_STOCK",
    };
    state.optionContracts.push(contract);
    state.instruments.push({
      id,
      symbol,
      name: `TSLA ${expiry} ${strike} ${type === "CALL" ? "Call" : "Put"}`,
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
      tick_rules: [],
    });
    const tsla = state.instruments.find((i) => i.id === INSTRUMENT_IDS.TSLA);
    if (tsla && !tsla.options_expiry_dates.includes(expiry)) {
      tsla.options_expiry_dates = [...tsla.options_expiry_dates, expiry].sort();
    }
  }
  const positions = state.positions[19816];
  const held = positions.find((p) => p.instrument_id === contract.id);
  if (held) {
    const next = String(BigInt(held.quantity) + BigInt(quantity));
    held.quantity = next;
    held.available_quantity = next;
  } else {
    positions.push({
      account_id: 19816,
      instrument_id: contract.id,
      instrument_type: "OPTION",
      symbol,
      position_type: "LONG",
      quantity,
      available_quantity: quantity,
      market_value: "0.00",
      underlying_instrument_id: INSTRUMENT_IDS.TSLA,
      underlying_instrument_type: "COMMON_STOCK",
    });
  }
  return { status: 200, data: { ok: true, instrument_id: contract.id, symbol, expiry } };
}
