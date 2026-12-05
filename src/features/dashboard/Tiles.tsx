import { Change, decimalSign, Skeleton, Tile } from "../../components";
import { fmtMoney, fmtPctRaw, fmtQty } from "../../lib/format";
import type { AccountBalances, MarginType } from "../../lib/types";
import { ratioPercent } from "../../lib/decimal";

const MARGIN_LABEL: Record<MarginType, string> = {
  NONE: "Cash",
  REG_T: "Reg T",
  PORTFOLIO_MARGIN: "Portfolio margin",
  RISK_BASED_HAIRCUT_BROKER_DEALER: "Risk-based haircut",
  RISK_BASED_HAIRCUT_MARKET_MAKER: "Risk-based haircut",
  CIRO: "CIRO",
  FUTURES_NLV: "Futures NLV",
  FUTURES_TOT_EQ: "Futures total equity",
  OTHER: "Other margin",
  UNKNOWN: "Margin",
};

/** "Reg T · 2× margin" (UI_SPEC §5.3) from `margin_type` + `multiplier`. */
export function buyingPowerSub(b: AccountBalances): string {
  if (b.margin_type === "NONE") return "Cash account";
  const label = MARGIN_LABEL[b.margin_type] ?? "Margin";
  if (b.multiplier && decimalSign(b.multiplier) === "positive") {
    return `${label} · ${fmtQty(b.multiplier)}× margin`;
  }
  return label;
}

/** "+0.82% today" = daily_pnl / sod equity (UI_SPEC §5.3); null when sod equity is 0/absent. */
export function dayPnlSub(b: AccountBalances): string | null {
  const pct = ratioPercent(b.daily_pnl, b.sod.equity);
  return pct === null ? null : `${fmtPctRaw(pct)} today`;
}

function marginUsed(b: AccountBalances): { value: string; sub?: string } {
  const usage = b.margin_details?.usage;
  if (!usage) return { value: "—" };
  return { value: fmtMoney(usage.used), sub: `of ${fmtMoney(usage.total)}` };
}

export function Tiles({ balances }: { balances: AccountBalances }) {
  const sign = decimalSign(balances.daily_pnl);
  const margin = marginUsed(balances);
  return (
    <div className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4">
      <Tile label="Net liquidation" value={fmtMoney(balances.equity)} />
      <Tile
        label="Day P&L"
        value={<Change value={balances.daily_pnl} />}
        tone={sign === "positive" ? "gain" : sign === "negative" ? "loss" : "neutral"}
        sub={dayPnlSub(balances) ?? undefined}
      />
      <Tile
        label="Buying power"
        value={fmtMoney(balances.buying_power)}
        sub={buyingPowerSub(balances)}
      />
      <Tile label="Margin used" value={margin.value} sub={margin.sub} />
    </div>
  );
}

export function TilesSkeleton() {
  return (
    <div
      className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4"
      data-testid="tiles-loading"
    >
      {[0, 1, 2, 3].map((i) => (
        <div key={i} className="flex flex-col gap-3 rounded-md border border-line bg-s1 p-4">
          <Skeleton w={96} h={11} />
          <Skeleton w="70%" h={24} />
          <Skeleton w={80} h={12} />
        </div>
      ))}
    </div>
  );
}
