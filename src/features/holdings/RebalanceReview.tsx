// "Rebalance review" (docs/UI_SPEC.md §10.9) and its results. All drafts go into one preview
// and one send, through the same path as the Guided trade (`useOrderReview`): the plan id is
// the proposal id, and the native dialogs, the cool-off and the N-rules are Rust's.
import { useEffect, useRef } from "react";
import { Badge, Button, Callout, Card, PracticeBadge } from "../../components";
import type { OrderDraft, PretradeFact, PreviewEntry, PreviewResult } from "../../lib/types";
import { FactList } from "../trade/FactList";
import { TRADE_COPY } from "../trade/copy";
import { ReviewControls } from "../trade/ReviewControls";
import {
  outcomeLines,
  unsigned,
  useOrderReview,
  type Outcome,
  type OutcomeLine,
} from "../trade/useOrderReview";
import { HOLDINGS_COPY } from "./copy";
import { useRebalanceStore, type Review } from "./rebalanceStore";

/** "Apple Inc. (AAPL)" for the fact sentences; the ticker alone when there is no name. */
function factName(symbol: string, name: string | undefined): string {
  return name && name !== symbol ? `${name} (${symbol})` : symbol;
}

function Row({
  entry,
  draft,
  name,
  facts,
}: {
  entry: PreviewEntry;
  draft: OrderDraft | undefined;
  /** ClearStreet's name, so a wrong company is easy to notice (L2). */
  name: string | undefined;
  /** What the journal will record as shown (M2). */
  facts: readonly PretradeFact[] | undefined;
}) {
  return (
    <li className="flex items-start gap-3 py-2" data-testid="preview-row">
      {entry.ok ? <Badge tone="gain">READY</Badge> : <Badge tone="loss">REJECTED</Badge>}
      <div className="flex min-w-0 flex-col gap-0.5">
        {/* `pre` keeps padded symbols exact (CLAUDE.md rule 6). */}
        <span className="font-num text-[13px] whitespace-pre text-text tabular-nums">
          {entry.summary}
        </span>
        {name && name !== draft?.symbol && (
          <span className="text-[12px] text-text-2" data-testid="instrument-name">
            {name}
          </span>
        )}
        {entry.ok ? (
          <>
            {draft && (
              <span className="text-[12px] text-text-2">
                {TRADE_COPY.estimated(draft.side, unsigned(entry.netAmount))}
              </span>
            )}
            {entry.errors.map((w, i) => (
              <span key={i} className="text-[12px] text-live">
                {w.description}
              </span>
            ))}
            {draft && facts && facts.length > 0 && (
              <div className="pt-1">
                <FactList
                  facts={facts}
                  name={factName(draft.symbol, name)}
                  label={HOLDINGS_COPY.factsFor(draft.symbol)}
                />
              </div>
            )}
          </>
        ) : (
          <span className="text-[12px] text-loss-text">{entry.errorMessage}</span>
        )}
      </div>
    </li>
  );
}

function OrderBatch({ drafts, proposalId, money, facts, names }: Review) {
  const onSend = useRebalanceStore((s) => s.onSend);
  // L4: a refusal that arrives after the user left the review is kept for their return.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const review = useOrderReview({
    drafts,
    planId: proposalId,
    money,
    onSend: (next) => onSend(next, mounted.current),
  });
  const entries = review.preview?.entries ?? [];
  const market = drafts.some((d) => d.orderType === "MARKET");
  return (
    <>
      {entries.length > 0 && (
        <div className="flex flex-col gap-1">
          <ul
            aria-label={HOLDINGS_COPY.previewList}
            className="flex flex-col divide-y divide-line-soft"
          >
            {entries.map((e) => (
              <Row
                key={e.clientOrderId}
                entry={e}
                draft={drafts.find((d) => d.draftId === e.draftId)}
                name={names[e.draftId]}
                facts={facts[e.draftId]}
              />
            ))}
          </ul>
          <p className="text-[12px] text-muted">
            {market ? TRADE_COPY.assumesMarket : TRADE_COPY.assumesLimit}
          </p>
        </div>
      )}
      <ReviewControls
        review={review}
        sendLabel={HOLDINGS_COPY.send(review.preview?.readyCount ?? drafts.length)}
        uncertainNote={HOLDINGS_COPY.uncertain}
      />
    </>
  );
}

export function RebalanceReview() {
  const review = useRebalanceStore((s) => s.review);
  return review && <ReviewPanel key={review.proposalId} review={review} />;
}

function ReviewPanel({ review }: { review: Review }) {
  const closeReview = useRebalanceStore((s) => s.closeReview);
  const sending = useRebalanceStore((s) => s.send?.state === "sending");
  const headingRef = useRef<HTMLSpanElement>(null);
  useEffect(() => headingRef.current?.focus(), []);
  return (
    <Card
      title={
        <span ref={headingRef} tabIndex={-1} className="outline-none">
          {HOLDINGS_COPY.reviewTitle}
        </span>
      }
      actions={
        <Button size="sm" variant="ghost" disabled={sending} onClick={closeReview}>
          {HOLDINGS_COPY.close}
        </Button>
      }
    >
      <div className="flex flex-col gap-4">
        <p className="flex items-center gap-2 text-[13px] font-semibold text-text">
          {review.money === "practice" ? TRADE_COPY.practiceMoney : TRADE_COPY.realMoney}
          {review.money === "practice" && <PracticeBadge />}
        </p>
        {review.notAdded.length > 0 && (
          <ul className="flex flex-col gap-1 text-[13px] text-live">
            {review.notAdded.map((n, i) => (
              <li key={i} className="whitespace-pre-wrap">
                {HOLDINGS_COPY.notAdded(n.symbol, n.message)}
              </li>
            ))}
          </ul>
        )}
        {review.drafts.length > 0 ? (
          <OrderBatch {...review} />
        ) : (
          <p className="text-[14px] text-text-2">{HOLDINGS_COPY.nothingToReview}</p>
        )}
      </div>
    </Card>
  );
}

/** Orders with the same result share one notice. */
function grouped(
  outcome: Outcome,
  preview: PreviewResult,
): { text: string; tone: OutcomeLine["tone"]; orders: string[] }[] {
  const groups: { text: string; tone: OutcomeLine["tone"]; orders: string[] }[] = [];
  for (const l of outcomeLines(outcome)) {
    const order =
      preview.entries.find((e) => e.clientOrderId === l.id)?.summary ?? l.symbol ?? l.id;
    const group = groups.find((g) => g.text === l.text);
    if (group) group.orders.push(order);
    else groups.push({ text: l.text, tone: l.tone, orders: [order] });
  }
  return groups;
}

/** What happened, shown until "Done" even if the user left the page meanwhile. */
export function RebalanceResults() {
  const send = useRebalanceStore((s) => s.send);
  const reviewing = useRebalanceStore((s) => s.review !== null);
  const clearSend = useRebalanceStore((s) => s.clearSend);
  // An open review shows its own progress and errors. A refusal kept after the user left
  // the page (L4) shows here: leaving closes the review.
  if (!send || reviewing) return null;
  if (send.state === "refused") {
    return (
      <Card title={HOLDINGS_COPY.resultsTitle} data-testid="rebalance-results">
        <div className="flex flex-col items-start gap-4">
          <div role="alert" className="w-full">
            <Callout tone="loss">
              <span>{send.error.message}</span>
              <span>{HOLDINGS_COPY.notSent}</span>
            </Callout>
          </div>
          <Button variant="primary" onClick={clearSend}>
            {HOLDINGS_COPY.done}
          </Button>
        </div>
      </Card>
    );
  }
  if (send.state === "sending") {
    return (
      <p role="status" className="text-[13px] text-muted">
        {HOLDINGS_COPY.sending}
      </p>
    );
  }
  const practice = send.state === "sent" && send.outcome.kind === "paper";
  return (
    <Card
      title={HOLDINGS_COPY.resultsTitle}
      actions={practice ? <PracticeBadge /> : undefined}
      data-testid="rebalance-results"
    >
      <div className="flex flex-col items-start gap-4">
        <div role="status" className="flex w-full flex-col gap-2">
          {send.state === "sent" ? (
            grouped(send.outcome, send.preview).map((g) => (
              <Callout key={g.text} tone={g.tone} title={g.text}>
                <ul className="flex flex-col gap-0.5">
                  {g.orders.map((o, i) => (
                    <li key={i} className="font-num whitespace-pre tabular-nums">
                      {o}
                    </li>
                  ))}
                </ul>
              </Callout>
            ))
          ) : (
            <Callout tone={send.error.kind === "outcome_unknown" ? "live" : "loss"}>
              <span>{send.error.message}</span>
              {send.error.kind === "outcome_unknown" && <span>{TRADE_COPY.unknown}</span>}
              <span>{HOLDINGS_COPY.uncertain}</span>
              {send.error.requestId && <span>Request ID: {send.error.requestId}</span>}
            </Callout>
          )}
        </div>
        <Button variant="primary" onClick={clearSend}>
          {HOLDINGS_COPY.done}
        </Button>
      </div>
    </Card>
  );
}
