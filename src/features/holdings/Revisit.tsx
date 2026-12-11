// "Revisit why you bought it" under a Guided Holdings row (UI_SPEC §10.8, N6-02). Which rows
// get it is `revisitRule.ts`; the coach is asked only when the button is pressed.
import { useQueries, useQueryClient } from "@tanstack/react-query";
import { useId, useMemo } from "react";
import { Button } from "../../components";
import { journalList } from "../../lib/ipc";
import type { CoachStatus, Money, PlanHealthReason } from "../../lib/types";
import { CapReached } from "../coach/CoachGate";
import { Answer } from "../coach/CoachParts";
import { COACH_COPY } from "../coach/copy";
import type { HoldingRow } from "../today/HoldingsCard";
import { journalKeyRoot } from "../trade/queries";
import { HOLDINGS_COPY } from "./copy";
import { bigMoveOrEarnings, hasJournalBuy, newYorkToday } from "./revisitRule";
import { askRevisit, useRevisitStore } from "./revisitStore";

/**
 * The instruments whose rows offer the button. The journal (local, free) is read only for rows
 * that moved enough, and only while the coach is on.
 */
export function useRevisitable(
  rows: readonly HoldingRow[] | undefined,
  money: Money | undefined,
  reasons: readonly PlanHealthReason[],
  coachOn: boolean,
): readonly string[] {
  const candidates = useMemo(() => {
    if (!coachOn || !rows || !money) return [];
    const today = newYorkToday();
    return rows
      .filter((r) => bigMoveOrEarnings(r.position, reasons, today))
      .map((r) => r.position.instrument_id);
  }, [rows, money, reasons, coachOn]);
  const buys = useQueries({
    queries: candidates.map((instrumentId) => ({
      // The same entries as the trade flow's buy reasons.
      queryKey: [...journalKeyRoot, "buy-reasons", instrumentId, money],
      queryFn: () => journalList({ instrumentId, money }),
    })),
  });
  return candidates.filter((_, i) => {
    const items = buys[i]?.data?.items;
    return items !== undefined && money !== undefined && hasJournalBuy(items, money);
  });
}

export function Revisit({
  row,
  status,
  offered,
}: {
  row: HoldingRow;
  status: CoachStatus;
  /** The row meets the rule now; an answer already given stays either way. */
  offered: boolean;
}) {
  const queryClient = useQueryClient();
  const id = useId();
  const instrumentId = row.position.instrument_id;
  const revisit = useRevisitStore((s) => s.byInstrument[instrumentId]);
  const name = row.name ? `${row.name} (${row.position.symbol})` : row.position.symbol;

  if (!revisit && !offered) return null;
  return (
    <div
      role="region"
      aria-label={HOLDINGS_COPY.revisitFor(name)}
      className="flex max-w-[72ch] flex-col items-start gap-2 py-1 whitespace-normal"
      data-testid="revisit"
    >
      {revisit?.answer ? (
        <>
          <Answer answer={revisit.answer} />
          <Button
            size="sm"
            variant="ghost"
            onClick={() => useRevisitStore.getState().dismiss(instrumentId)}
          >
            {COACH_COPY.dismiss}
          </Button>
        </>
      ) : revisit?.asking ? (
        <p role="status" className="text-[13px] text-muted">
          {HOLDINGS_COPY.revisitAsking}
        </p>
      ) : status.capReached ? (
        <CapReached cap={status.cap} />
      ) : (
        <>
          <span id={`${id}-name`} className="sr-only">
            {name}
          </span>
          <Button
            size="sm"
            variant="secondary"
            aria-describedby={`${id}-name`}
            onClick={() => void askRevisit(queryClient, instrumentId)}
          >
            {HOLDINGS_COPY.revisit}
          </Button>
        </>
      )}
      {revisit?.error && (
        <p className="text-[13px] text-loss-text" data-testid="coach-problem">
          {revisit.error.message}
          {revisit.error.requestId && (
            <span className="font-num text-[12px]"> Request ID: {revisit.error.requestId}</span>
          )}
        </p>
      )}
    </div>
  );
}
