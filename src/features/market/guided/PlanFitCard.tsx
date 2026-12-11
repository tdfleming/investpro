// "How it fits your plan" on the Guided company page (docs/UI_SPEC.md §10.5). No AI: every
// figure and the over-limit decision come from Rust (`guided_instrument_fit`); this only
// phrases them. Shown whether the coach is on or off.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { Card, ErrorState, PracticeBadge, Skeleton } from "../../../components";
import { AlertTriangleIcon } from "../../../components/icons";
import { useTauriEvent } from "../../../lib/events";
import { fmtMoney } from "../../../lib/format";
import { guidedInstrumentFit } from "../../../lib/ipc";
import { toAppError, type InstrumentFit } from "../../../lib/types";
import { useSelectedAccountId } from "../../orders/useOrderData";
import { useModeStore } from "../../shell/modeStore";

export const FIT_COPY = {
  title: "How it fits your plan",
  owned: (value: string, pct: string | null) =>
    pct === null ? `You own ${value}.` : `You own ${value} (${pct}% of your portfolio).`,
  none: "You don't own any.",
  after: (amount: string, pct: string) =>
    `Buying ${amount} would make it ${pct}% of your portfolio.`,
  unknownTotal: "Your portfolio's value isn't known right now, so some numbers are missing.",
  limit: (pct: string) => `Your limit is ${pct}%.`,
  sector: (n: number, sector: string) =>
    `You already own ${n} other ${sector} ${n === 1 ? "company" : "companies"}.`,
} as const;

const fitKeyRoot = ["guided", "fit"] as const;
/** Values move with prices; the holdings themselves are watched through events. */
const FIT_REFRESH_MS = 60_000;

/** "1000.00" → "$1,000". */
const wholeDollars = (value: string) => fmtMoney(value).replace(/\.00$/, "");

function useInstrumentFit(instrumentId: string) {
  const queryClient = useQueryClient();
  const accountId = useSelectedAccountId();
  const money = useModeStore((s) => s.state?.money);
  const epoch = useModeStore((s) => s.state?.epoch);
  const refetch = () => void queryClient.invalidateQueries({ queryKey: fitKeyRoot });

  // Read again when what is held changes, not on every price.
  const held = useRef<string | null>(null);
  function onHoldings(rows: readonly { id: string; quantity: string }[]) {
    const now = rows
      .map((r) => `${r.id}:${r.quantity}`)
      .sort()
      .join("|");
    if (held.current !== null && held.current !== now) refetch();
    held.current = now;
  }
  useTauriEvent("position-update", (p) => {
    if (money !== "real") return;
    onHoldings(p.positions.map((x) => ({ id: x.instrument_id, quantity: x.quantity })));
  });
  useTauriEvent("paper-update", (p) => {
    if (money !== "practice") return;
    onHoldings(p.positions.map((x) => ({ id: x.instrumentId, quantity: x.quantity })));
  });
  useTauriEvent("plan-health", refetch);

  return useQuery({
    queryKey: [...fitKeyRoot, accountId, money, epoch, instrumentId],
    queryFn: () => guidedInstrumentFit(instrumentId),
    enabled: money !== undefined,
    refetchInterval: FIT_REFRESH_MS,
    // Coming back after a trade must not show the old holding first.
    gcTime: 0,
  });
}

export function PlanFitCard({ instrumentId }: { instrumentId: string }) {
  const fit = useInstrumentFit(instrumentId);
  const practice = useModeStore((s) => s.state?.money === "practice");
  return (
    <Card
      title={FIT_COPY.title}
      actions={practice ? <PracticeBadge /> : undefined}
      data-testid="plan-fit"
    >
      {fit.isError ? (
        // Also when an older answer is at hand: "You don't own any." may no longer be true.
        <ErrorState error={toAppError(fit.error)} onRetry={() => void fit.refetch()} />
      ) : !fit.data ? (
        <div aria-busy="true" className="flex flex-col gap-2">
          <Skeleton w="60%" h={16} />
          <Skeleton w="80%" h={16} />
        </div>
      ) : (
        <Fit fit={fit.data} />
      )}
    </Card>
  );
}

function Fit({ fit }: { fit: InstrumentFit }) {
  const { owned, weightAfterPct, limitPct, sector, sameSectorCount } = fit;
  return (
    <div className="flex flex-col gap-1.5 text-[14px] text-text-2">
      <p>{owned ? FIT_COPY.owned(fmtMoney(owned.value), owned.weightPct) : FIT_COPY.none}</p>
      <p>
        {weightAfterPct === null
          ? FIT_COPY.unknownTotal
          : FIT_COPY.after(wholeDollars(fit.exampleAmount), weightAfterPct)}
      </p>
      {limitPct !== null &&
        (fit.overLimit ? (
          <p data-testid="fit-over-limit" className="flex items-center gap-1.5 text-live">
            <AlertTriangleIcon size={14} className="shrink-0" />
            {FIT_COPY.limit(limitPct)}
          </p>
        ) : (
          <p>{FIT_COPY.limit(limitPct)}</p>
        ))}
      {sector !== null && sameSectorCount !== null && sameSectorCount > 0 && (
        <p>{FIT_COPY.sector(sameSectorCount, sector)}</p>
      )}
    </div>
  );
}
