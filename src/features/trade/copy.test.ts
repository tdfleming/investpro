// N3-05: the step-5 fact sentences (UI_SPEC §10.6, exact copy) from Rust's figure keys
// (`guided/facts.rs`), the request builder and the advice-language rules (§10.13).
import { describe, expect, it } from "vitest";
import type { PretradeFact } from "../../lib/types";
import { factText, fmtDay, TRADE_COPY } from "./copy";
import { buildPlanRequest, emptyTradeForm, isPositiveDecimal } from "./tradeSchema";

const N = "Apple Inc. (AAPL)";
const f = (kind: PretradeFact["kind"], figures: Record<string, string> = {}): PretradeFact => ({
  kind,
  level: "warn",
  figures,
});

describe("factText", () => {
  it.each<[PretradeFact, string]>([
    [f("fits_plan", { weightPct: "4.2", limitPct: "10" }), "Fits your plan's limits."],
    [
      f("over_limit", { weightPct: "12.3", limitPct: "10", ceilingPct: "35" }),
      `This makes ${N} 12.3% of your portfolio, above your 10% limit.`,
    ],
    [
      f("core_over_target", { weightPct: "72", targetPct: "60" }),
      "Broad funds would be 72%, above your plan's 60% plus 10.",
    ],
    [f("cash_after", { cash: "1000.00" }), "You'd have $1,000.00 cash left."],
    [
      f("earnings_soon", { date: "2026-12-11" }),
      `${N} reports earnings on Dec 11, 2026. Prices often move a lot around earnings.`,
    ],
    [
      f("chasing", { pct: "12.5" }),
      `${N} is up 12.5% today. Buying after a big jump is called chasing.`,
    ],
    [
      f("panic_sell", { pct: "6.1" }),
      `${N} is down 6.1% today and you'd sell at a loss. Some people sell after a drop and regret it. Is this part of your plan?`,
    ],
    [
      f("wash_sale_may", { date: "2026-12-01" }),
      `You bought or sold ${N} in the last 30 days. Selling at a loss and buying back within 30 days may affect taxes (a 'wash sale'). Check with a tax professional.`,
    ],
    [f("recent_trade", { date: "2026-11-29" }), `You traded ${N} on Nov 29, 2026.`],
    [f("day_trade", { count: "1" }), "This would be a day trade (bought and sold the same day)."],
    [
      f("cool_off", { pct: "25" }),
      "This order is 25% of your portfolio. You'll get a 30-second pause before you can send it.",
    ],
  ])("%o", (fact, text) => {
    expect(factText(fact, N)).toBe(text);
  });

  it("fmtDay keeps the calendar date (no time zone shift)", () => {
    expect(fmtDay("2026-01-01")).toBe("Jan 1, 2026");
    expect(fmtDay("bad")).toBe("bad");
  });
});

describe("buildPlanRequest", () => {
  const inst = { id: "i-1", symbol: "AAPL", name: "Apple Inc." };
  it("needs an instrument, a reason and an amount above zero", () => {
    const v = { ...emptyTradeForm(), reason: "core_plan" as const, amount: "0" };
    expect(buildPlanRequest(null, { ...v, amount: "5" })).toBeNull();
    expect(buildPlanRequest(inst, { ...v, reason: "" })).toBeNull();
    expect(buildPlanRequest(inst, v)).toBeNull();
    expect(buildPlanRequest(inst, { ...v, amount: "." })).toBeNull();
    expect(buildPlanRequest(inst, { ...v, amount: "5.5" })).toEqual({
      instrumentId: "i-1",
      side: "BUY",
      amount: { dollars: "5.5" },
      orderType: "LIMIT",
      timeInForce: "DAY",
      reason: "core_plan",
    });
  });

  it("all: SELL only; a market order sends no limit; the note is trimmed", () => {
    const v = { ...emptyTradeForm("SELL"), reason: "need_cash" as const, unit: "all" as const };
    expect(buildPlanRequest(inst, { ...v, side: "BUY" })).toBeNull();
    expect(
      buildPlanRequest(inst, { ...v, orderType: "MARKET", limitPrice: "9", reasonNote: " x " }),
    ).toEqual({
      instrumentId: "i-1",
      side: "SELL",
      amount: { all: true },
      orderType: "MARKET",
      timeInForce: "DAY",
      reason: "need_cash",
      reasonNote: "x",
    });
    expect(buildPlanRequest(inst, { ...v, reasonNote: "a".repeat(281) })).toBeNull();
  });

  it("isPositiveDecimal compares exactly, never as a float", () => {
    expect(isPositiveDecimal("0.00000001")).toBe(true);
    expect(isPositiveDecimal("0")).toBe(false);
    expect(isPositiveDecimal("")).toBe(false);
  });
});

describe("advice-language rules (UI_SPEC §10.13)", () => {
  const BANNED = [
    "you should buy",
    "you should sell",
    "you should invest",
    "i recommend",
    "i'd recommend",
    "my recommendation",
    "buy now",
    "sell now",
    "act now",
    "don't miss",
    "guaranteed",
    "can't lose",
    "risk-free",
    "sure thing",
    "will go up",
    "will go down",
    "will rise",
    "will fall",
    "best stock",
    "safe investment",
    "you can't go wrong",
    "get rich",
  ];
  it("no Guided trade string uses a banned phrase", () => {
    const strings: string[] = [];
    for (const v of Object.values(TRADE_COPY)) {
      if (typeof v === "string") strings.push(v);
      else strings.push(String((v as (...a: string[]) => unknown)("BUY", "1", "Name", "1")));
    }
    const all = strings.join("\n").toLowerCase();
    for (const b of BANNED) expect(all).not.toContain(b);
  });
});
