import { describe, expect, it } from "vitest";
import type { BroadFund, PaperPosition } from "../../lib/types";
import {
  BROAD_FUNDS_RETRY_MS,
  broadFundsRefetchInterval,
  paperHoldingPositions,
  paperNames,
} from "./queries";

const fund = (instrumentId: string | null): BroadFund => ({
  symbol: "VTI",
  instrumentId,
  name: "Vanguard Total Stock Market ETF",
  whatItIs: "Thousands of US companies.",
});

describe("useBroadFunds refetch", () => {
  it("re-reads every 5 minutes while an id is unresolved, never once all resolved", () => {
    expect(BROAD_FUNDS_RETRY_MS).toBe(300_000);
    expect(broadFundsRefetchInterval([fund("id-1"), fund(null)])).toBe(300_000);
    expect(broadFundsRefetchInterval([fund("id-1")])).toBe(false);
    expect(broadFundsRefetchInterval(undefined)).toBe(false);
  });
});

describe("paper holdings (N2-03)", () => {
  const base: PaperPosition = {
    instrumentId: "id-1",
    symbol: "VTI",
    name: "VTI",
    quantity: "3",
    avgPrice: "250",
    costBasis: "750",
    lastPrice: null,
    marketValue: null,
    unrealizedPnl: null,
    unrealizedPnlPct: null,
  };

  it("a holding without a quote counts at cost, like the paper account", () => {
    const [p] = paperHoldingPositions([base]);
    expect(p.market_value).toBe("750");
    expect(p.instrument_type).toBe("COMMON_STOCK");
    expect(p.position_type).toBe("LONG");
    expect(p.unrealized_pnl).toBeNull();
  });

  it("names skip the symbol fallback", () => {
    expect(paperNames([base]).size).toBe(0);
    expect(paperNames([{ ...base, name: "Vanguard Total" }]).get("id-1")).toBe("Vanguard Total");
  });
});
