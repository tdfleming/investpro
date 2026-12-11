// Holdings (`/holdings`, docs/UI_SPEC.md §10.5): the mix against the plan with "Rebalance…"
// (the coach), and the plain-language holdings table. The coach is asked only by a press of
// "Rebalance…"; its suggestion becomes orders only through "Review orders" and the normal
// preview, native dialog and submit (`RebalanceReview`). Rows that moved a lot offer
// "Revisit why you bought it" (`Revisit`), asked for only by its button.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useLocation } from "react-router-dom";
import { Button, Card, ErrorState, PracticeBadge, Skeleton } from "../../components";
import { coachProposalToDrafts } from "../../lib/ipc";
import { toAppError, type CoachProposalOf } from "../../lib/types";
import { CoachGate } from "../coach/CoachGate";
import { useCoachStatus } from "../coach/queries";
import { COACH_COPY } from "../coach/copy";
import { SuggestionCard } from "../coach/SuggestionCard";
import { RealMoneyChip } from "../shell/ModeChips";
import { useModeStore } from "../shell/modeStore";
import { TODAY_COPY } from "../today/copy";
import { MixBar } from "../today/HealthCard";
import { HoldingsCard } from "../today/HoldingsCard";
import { usePlanCurrent, usePlanHealth } from "../today/queries";
import { useHoldings, useHoldingsCard } from "../today/useHoldings";
import { HOLDINGS_COPY } from "./copy";
import { RebalanceResults, RebalanceReview } from "./RebalanceReview";
import { Revisit, useRevisitable } from "./Revisit";
import { rebalanceSuggestion, useRebalanceStore } from "./rebalanceStore";

export function HoldingsPage() {
  const money = useModeStore((s) => s.state?.money);
  const practice = money === "practice";
  const { card } = useHoldingsCard(useHoldings());
  const coach = useCoachStatus().data;
  const health = usePlanHealth().data;
  const reasons = health && health.money === money ? health.reasons : NO_REASONS;
  const offered = useRevisitable(card.rows, money, reasons, coach?.enabled === true);
  const { hash } = useLocation();
  const mixRef = useRef<HTMLElement>(null);

  // "Rebalance…" on Today leads here.
  useEffect(() => {
    if (hash === "#rebalance") mixRef.current?.focus();
  }, [hash]);

  // A review never outlives the page: coming back starts from "Review orders" again.
  useEffect(() => () => useRebalanceStore.getState().closeReview(), []);

  return (
    <section aria-labelledby="holdings-title" className="flex flex-col gap-6">
      <header className="flex items-center gap-3">
        <h1 id="holdings-title" className="text-[22px] font-bold text-text">
          {HOLDINGS_COPY.title}
        </h1>
        {practice ? <PracticeBadge /> : <RealMoneyChip />}
      </header>
      <section
        id="rebalance"
        ref={mixRef}
        tabIndex={-1}
        aria-label={TODAY_COPY.health.mixTitle}
        className="flex flex-col gap-4 outline-none"
      >
        <MixCard />
        <Suggestion />
        <RebalanceReview />
        <RebalanceResults />
      </section>
      <HoldingsCard
        {...card}
        belowRow={(r) =>
          coach?.enabled ? (
            <Revisit row={r} status={coach} offered={offered.includes(r.position.instrument_id)} />
          ) : null
        }
      />
    </section>
  );
}

const NO_REASONS: never[] = [];

function MixCard() {
  const health = usePlanHealth();
  const target = usePlanCurrent().data?.accepted?.targetMix ?? null;
  return (
    <Card title={HOLDINGS_COPY.mixTitle}>
      <div className="flex flex-col gap-4">
        {health.data?.mix ? (
          <MixBar now={health.data.mix} target={target} />
        ) : health.data ? (
          <p className="text-[14px] text-text-2">{TODAY_COPY.health.mixUnknown}</p>
        ) : health.isPending ? (
          <Skeleton w="100%" h={40} />
        ) : null}
        {health.isError && (
          <ErrorState error={toAppError(health.error)} onRetry={() => void health.refetch()} />
        )}
        <CoachGate off={HOLDINGS_COPY.rebalanceOff}>
          <AskForRebalance />
        </CoachGate>
      </div>
    </Card>
  );
}

function AskForRebalance() {
  const queryClient = useQueryClient();
  const { asking, error } = rebalanceSuggestion.useStore();
  const sending = useRebalanceStore((s) => s.send?.state === "sending");
  return (
    <div className="flex flex-col items-start gap-2">
      <Button
        disabled={asking || sending}
        aria-describedby="rebalance-hint"
        onClick={() => {
          useRebalanceStore.getState().closeReview();
          void rebalanceSuggestion.ask(queryClient);
        }}
      >
        {HOLDINGS_COPY.rebalance}
      </Button>
      <p id="rebalance-hint" className="text-[12px] text-muted">
        {HOLDINGS_COPY.rebalanceHint}
      </p>
      {asking && (
        <p role="status" className="text-[13px] text-muted">
          {HOLDINGS_COPY.asking}
        </p>
      )}
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error.message}
        </p>
      )}
    </div>
  );
}

function Suggestion() {
  const proposal = rebalanceSuggestion.useStore((s) => s.proposal);
  const reviewing = useRebalanceStore((s) => s.review !== null);
  // Keyed, so a new suggestion never shows the old one's error.
  return proposal && !reviewing ? <SuggestionBody key={proposal.proposalId} p={proposal} /> : null;
}

function SuggestionBody({ p }: { p: CoachProposalOf<"rebalance"> }) {
  const money = useModeStore((s) => s.state?.money);
  const sending = useRebalanceStore((s) => s.send?.state === "sending");
  const [opening, setOpening] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  async function review() {
    if (!money || opening) return;
    setOpening(true);
    setError(null);
    try {
      const result = await coachProposalToDrafts(p.proposalId);
      // Gone: the user left, dismissed it, or switched the money or account meanwhile.
      if (mounted.current) {
        useRebalanceStore.getState().openReview({ proposalId: p.proposalId, money, ...result });
      }
    } catch (e) {
      const err = toAppError(e);
      if (!mounted.current) return;
      // Expired in Rust: this suggestion can't be used any more.
      if (err.kind === "validation") rebalanceSuggestion.fail(err);
      else setError(err.message);
    } finally {
      setOpening(false);
    }
  }

  return (
    <SuggestionCard
      title={HOLDINGS_COPY.suggestedTitle}
      actions={
        <>
          {p.lines.length > 0 && (
            <Button variant="primary" disabled={opening || sending} onClick={() => void review()}>
              {opening ? HOLDINGS_COPY.opening : HOLDINGS_COPY.reviewOrders}
            </Button>
          )}
          <Button variant="ghost" onClick={rebalanceSuggestion.clear}>
            {COACH_COPY.dismiss}
          </Button>
        </>
      }
    >
      {p.lines.length > 0 && (
        <ul aria-label={HOLDINGS_COPY.suggestedOrders} className="flex flex-col gap-1">
          {p.lines.map((line, i) => (
            <li key={i} className="font-num text-[13px] whitespace-pre-wrap text-text tabular-nums">
              {line}
            </li>
          ))}
        </ul>
      )}
      <p className="max-w-[72ch] text-[14px] text-text-2">{p.explanation}</p>
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error}
        </p>
      )}
    </SuggestionCard>
  );
}
