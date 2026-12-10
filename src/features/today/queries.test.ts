import { describe, expect, it } from "vitest";
import type { BroadFund } from "../../lib/types";
import { BROAD_FUNDS_RETRY_MS, broadFundsRefetchInterval } from "./queries";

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
