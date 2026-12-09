// Moving prices for the stateful mock (task P5-03: "a price alert fires against the mock").
//
// - Scenario `prices`: "static" (default) | "ramp_up" | "ramp_down". While ramping, every
//   `GET /v1/market-data/snapshot?instrument_ids=…` first moves each requested seeded stock
//   by 1 % of its previous close (at least one cent), so a price walks across an alert
//   threshold over successive polls.
// - `POST /__mock/price` `{ "instrument_id" | "symbol": "...", "price": "215.00" }` sets
//   one stock's price at once.
//
// A move updates the snapshot (last trade, quote, change, change %, high/low) and every
// account's position in that instrument (price, market value, P&L), so position P&L
// alerts move too. Options are left alone (their prices don't follow the underlying here).
// All arithmetic is on integer cents: no floating-point money.

export const PRICE_SCENARIOS = ["static", "ramp_up", "ramp_down"];

const PRICE_RE = /^\d{1,9}(?:\.\d{1,2})?$/;

/** "210.12" → 21012 (at most 2 decimals; null otherwise). */
export function toCents(value) {
  if (typeof value !== "string") return null;
  const m = /^(-?)(\d+)(?:\.(\d{1,2}))?$/.exec(value);
  if (!m) return null;
  const cents = Number(m[2]) * 100 + Number((m[3] ?? "").padEnd(2, "0"));
  return m[1] === "-" ? -cents : cents;
}

/** 21012 → "210.12", -5 → "-0.05". */
export function fromCents(cents) {
  const sign = cents < 0 ? "-" : "";
  const abs = Math.abs(cents);
  return `${sign}${Math.trunc(abs / 100)}.${String(abs % 100).padStart(2, "0")}`;
}

/** num / den × 100 as a 4-decimal string, half away from zero (integers only). */
function percent4(num, den) {
  if (den === 0) return null;
  const n = BigInt(num) * 1_000_000n;
  const d = BigInt(den);
  const neg = n < 0n !== d < 0n;
  const an = n < 0n ? -n : n;
  const ad = d < 0n ? -d : d;
  let q = an / ad;
  if ((an % ad) * 2n >= ad) q += 1n;
  const s = String(q).padStart(5, "0");
  const out = `${s.slice(0, -4)}.${s.slice(-4)}`;
  return neg && q !== 0n ? `-${out}` : out;
}

/** Seeded stocks only (not option contracts or unknown ids). */
function isMovable(state, instrumentId) {
  const inst = state.instruments.find((i) => i.id === instrumentId);
  return Boolean(inst && inst.instrument_type !== "OPTION" && state.snapshots[instrumentId]);
}

/** Sets `instrumentId`'s price (integer cents) in its snapshot and every position. */
export function applyPrice(state, instrumentId, cents) {
  const snap = state.snapshots[instrumentId];
  if (!snap) return false;
  const price = fromCents(cents);
  snap.last_trade = { ...(snap.last_trade ?? { size: 100 }), price };
  if (snap.last_quote) {
    snap.last_quote = {
      ...snap.last_quote,
      bid: fromCents(Math.max(cents - 2, 0)),
      ask: fromCents(cents + 2),
      midpoint: price,
    };
  }
  const session = snap.session;
  const prev = toCents(session?.previous_close ?? "");
  if (session && prev !== null) {
    session.change = fromCents(cents - prev);
    session.change_percent = percent4(cents - prev, prev);
    const high = toCents(session.high ?? "");
    const low = toCents(session.low ?? "");
    if (high !== null && cents > high) session.high = price;
    if (low !== null && cents < low) session.low = price;
  }

  for (const positions of Object.values(state.positions)) {
    for (const p of positions) {
      if (p.instrument_id !== instrumentId) continue;
      const qty = Number(p.quantity);
      if (!Number.isInteger(qty)) continue;
      const marketValue = qty * cents;
      p.instrument_price = price;
      p.market_value = fromCents(marketValue);
      const cost = toCents(p.cost_basis ?? "");
      if (cost !== null) {
        p.unrealized_pnl = fromCents(marketValue - cost);
        p.unrealized_pnl_pct = percent4(marketValue - cost, Math.abs(cost));
      }
      const close = toCents(p.closing_price ?? "");
      if (close !== null) {
        const daily = qty * (cents - close);
        p.daily_unrealized_pnl = fromCents(daily);
        p.daily_unrealized_pnl_pct = percent4(daily, Math.abs(qty * close));
      }
    }
  }
  return true;
}

/** One ramp step for each requested seeded stock (called before serving a snapshot). */
export function stepPrices(state, scenario, ids) {
  if (scenario.prices !== "ramp_up" && scenario.prices !== "ramp_down") return;
  const dir = scenario.prices === "ramp_up" ? 1 : -1;
  for (const id of new Set(ids)) {
    if (!isMovable(state, id)) continue;
    const snap = state.snapshots[id];
    const current = toCents(snap.last_trade?.price ?? snap.last_quote?.midpoint ?? "");
    const prev = toCents(snap.session?.previous_close ?? "") ?? current;
    if (current === null || prev === null) continue;
    const step = Math.max(1, Math.round(prev / 100));
    applyPrice(state, id, Math.max(1, current + dir * step));
  }
}

/** `POST /__mock/price` body → `{ ok, instrument_id, price }` or `{ error }`. */
export function setPriceFromBody(state, body) {
  if (body === null || typeof body !== "object" || Array.isArray(body)) {
    return { status: 400, error: "Body must be a JSON object." };
  }
  if (typeof body.price !== "string" || !PRICE_RE.test(body.price) || toCents(body.price) <= 0) {
    return {
      status: 400,
      error: 'price must be a decimal string like "215.00" (> 0, ≤ 2 decimals).',
    };
  }
  const key = body.instrument_id ?? body.symbol;
  const inst =
    typeof key === "string"
      ? state.instruments.find((i) => i.id === key || i.symbol === key)
      : undefined;
  if (!inst || !isMovable(state, inst.id)) {
    return { status: 404, error: "Unknown or non-stock instrument (use a seeded stock)." };
  }
  applyPrice(state, inst.id, toCents(body.price));
  return {
    status: 200,
    data: { ok: true, instrument_id: inst.id, price: fromCents(toCents(body.price)) },
  };
}
