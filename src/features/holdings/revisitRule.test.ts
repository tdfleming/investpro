// N6-02: when a Holdings row offers "Revisit why you bought it" (IPC.md N6 decisions). Exact
// decimal edges: 5% either way on the day, 20% either way on the position, earnings within 7 days.
import { describe, expect, it } from "vitest";
import type { JournalEntry, PlanHealthReason, Position } from "../../lib/types";
import { bigMoveOrEarnings, hasJournalBuy } from "./revisitRule";

const ID = "inst-1";
const TODAY = "2026-12-11";

const position = (o: Partial<Position> = {}): Position => ({
  account_id: 1,
  instrument_id: ID,
  instrument_type: "COMMON_STOCK",
  symbol: "AAPL",
  position_type: "LONG",
  quantity: "10",
  available_quantity: "10",
  market_value: "1000",
  instrument_price: "100.00",
  closing_price: "100.00",
  unrealized_pnl_pct: "0",
  ...o,
});

const moved = (p: Position, reasons: PlanHealthReason[] = []) =>
  bigMoveOrEarnings(p, reasons, TODAY);

describe("the move part of the rule", () => {
  it.each([
    ["105.00", true],
    ["95.00", true],
    ["104.99", false],
    ["95.01", false],
    ["100.00", false],
  ])("day move: price %s against a close of 100 → %s", (price, expected) => {
    expect(moved(position({ instrument_price: price }))).toBe(expected);
  });

  it("is exact, with no float and no rounding", () => {
    // 5% of 0.3 is 0.015 exactly; 0.1 + 0.2 isn't 0.3 in floats.
    expect(moved(position({ closing_price: "0.3", instrument_price: "0.315" }))).toBe(true);
    expect(moved(position({ closing_price: "0.3", instrument_price: "0.285" }))).toBe(true);
    // 4.99999667%: a percent rounded to 4 places would say 5.0000.
    expect(moved(position({ closing_price: "0.3", instrument_price: "0.31499999" }))).toBe(false);
  });

  it("uses the API's day percent when there is no price or close", () => {
    const base = { instrument_price: null, closing_price: null };
    expect(moved(position({ ...base, daily_unrealized_pnl_pct: "5" }))).toBe(true);
    expect(moved(position({ ...base, daily_unrealized_pnl_pct: "−5.00" }))).toBe(true);
    expect(moved(position({ ...base, daily_unrealized_pnl_pct: "-4.9999" }))).toBe(false);
    expect(moved(position({ ...base, daily_unrealized_pnl_pct: null }))).toBe(false);
    expect(moved(position({ ...base, daily_unrealized_pnl_pct: "n/a" }))).toBe(false);
  });

  it.each([
    ["20", true],
    ["20.00", true],
    ["-20", true],
    ["19.9999", false],
    ["-19.99", false],
    [null, false],
  ])("gain or loss on the position %s%% → %s", (pct, expected) => {
    expect(moved(position({ unrealized_pnl_pct: pct }))).toBe(expected);
  });

  it("takes a big_move reason for this instrument only", () => {
    const reason = (instrumentId: string, changePct: string): PlanHealthReason => ({
      kind: "big_move",
      severity: "info",
      instrumentId,
      figures: { changePct },
    });
    const quiet = position({ instrument_price: null, closing_price: null });
    expect(moved(quiet, [reason(ID, "-5")])).toBe(true);
    expect(moved(quiet, [reason(ID, "4.9")])).toBe(false);
    expect(moved(quiet, [reason("other", "12")])).toBe(false);
  });

  it.each([
    ["2026-12-11", true],
    ["2026-12-18", true],
    ["2026-12-19", false],
    ["2026-12-10", false],
    ["soon", false],
  ])("earnings on %s (today 2026-12-11) → %s", (date, expected) => {
    const reason: PlanHealthReason = {
      kind: "earnings_soon",
      severity: "info",
      instrumentId: ID,
      figures: { date },
    };
    expect(moved(position(), [reason])).toBe(expected);
  });
});

describe("hasJournalBuy", () => {
  const trade = (o: Partial<JournalEntry>): JournalEntry => ({
    id: "j",
    money: "real",
    kind: "trade",
    instrumentId: ID,
    side: "BUY",
    facts: [],
    clientOrderIds: [],
    outcome: "filled",
    createdAt: "2026-11-01T15:00:00Z",
    updatedAt: "2026-11-01T15:00:00Z",
    ...o,
  });

  it("needs a buy in the money in use", () => {
    expect(hasJournalBuy([trade({})], "real")).toBe(true);
    expect(hasJournalBuy([trade({})], "practice")).toBe(false);
    expect(hasJournalBuy([trade({ side: "SELL" })], "real")).toBe(false);
    expect(hasJournalBuy([trade({ kind: "note", side: undefined })], "real")).toBe(false);
    expect(hasJournalBuy([], "real")).toBe(false);
  });
});
