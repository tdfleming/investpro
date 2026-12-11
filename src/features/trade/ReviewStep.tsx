// UI_SPEC §10.6 step 6, "Review and confirm", and the results. Previewing and sending
// (and every rule about never sending twice) is in `useOrderReview`.
import { useId, useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Button, Callout, PracticeBadge } from "../../components";
import { journalAdd } from "../../lib/ipc";
import { toAppError, type GuidedOrderPlan, type Money } from "../../lib/types";
import { TRADE_COPY } from "./copy";
import { journalKeyRoot } from "./queries";
import { ReviewControls } from "./ReviewControls";
import { outcomeLines, unsigned, useOrderReview, type Outcome } from "./useOrderReview";

export function ReviewStep({
  plan,
  name,
  instrumentId,
  money,
  onFinished,
}: {
  plan: GuidedOrderPlan;
  name: string;
  instrumentId: string;
  money: Money;
  onFinished: () => void;
}) {
  const practice = money === "practice";
  const [outcome, setOutcome] = useState<Outcome | null>(null);
  const drafts = useMemo(() => [plan.draft], [plan]);
  const review = useOrderReview({
    drafts,
    planId: plan.planId,
    money,
    onSend: (s) => {
      if (s.state !== "sent") return;
      setOutcome(s.outcome);
      onFinished();
    },
  });
  const entry = review.preview?.entries[0];

  if (outcome) {
    return <Results outcome={outcome} money={money} instrumentId={instrumentId} />;
  }

  const market = plan.draft.orderType === "MARKET";
  const limit = plan.draft.limitPrice ?? plan.limitPrice;
  const estimate = entry?.ok ? unsigned(entry.netAmount) : plan.estimatedAmount;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-1.5 rounded-md border border-line bg-s1 p-4">
        <p className="text-[16px] font-semibold text-text">
          {market
            ? TRADE_COPY.reviewLineMarket(plan.draft.side, plan.draft.quantity, name)
            : TRADE_COPY.reviewLine(plan.draft.side, plan.draft.quantity, name, limit)}
        </p>
        <p className="font-num text-[14px] text-text-2 tabular-nums">
          {TRADE_COPY.estimated(plan.draft.side, estimate)}
        </p>
        <p className="text-[12px] text-muted">
          {market ? TRADE_COPY.assumesMarket : TRADE_COPY.assumesLimit}
        </p>
        <p className="flex items-center gap-2 text-[13px] font-semibold text-text">
          {practice ? TRADE_COPY.practiceMoney : TRADE_COPY.realMoney}
          {practice && <PracticeBadge />}
        </p>
      </div>

      <ReviewControls review={review} sendLabel={TRADE_COPY.send}>
        {entry && !entry.ok && (
          <Callout tone="loss" role="alert" title={TRADE_COPY.rejected(entry.errorMessage)} />
        )}
      </ReviewControls>
    </div>
  );
}

function Results({
  outcome,
  money,
  instrumentId,
}: {
  outcome: Outcome;
  money: Money;
  instrumentId: string;
}) {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const id = useId();
  const [note, setNote] = useState("");
  const [noteError, setNoteError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [saving, setSaving] = useState(false);

  async function saveNote() {
    setNoteError(null);
    setSaving(true);
    try {
      await journalAdd({ money, instrumentId, note });
      setSaved(true);
      void queryClient.invalidateQueries({ queryKey: journalKeyRoot });
    } catch (e) {
      const err = toAppError(e);
      setNoteError(err.details?.note ?? err.message);
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="flex flex-col gap-4" data-testid="trade-results">
      <div role="status" className="flex flex-col gap-2">
        {money === "practice" && <PracticeBadge className="self-start" />}
        {outcomeLines(outcome).map((l, i) => (
          <Callout key={i} tone={l.tone} title={l.text} />
        ))}
      </div>
      {saved ? (
        <p role="status" className="text-[13px] text-text-2">
          {TRADE_COPY.noteSaved}
        </p>
      ) : (
        <div className="flex flex-col gap-2">
          <label htmlFor={`${id}-note`} className="text-[12px] font-semibold text-muted">
            {TRADE_COPY.addNote}
          </label>
          <textarea
            id={`${id}-note`}
            rows={3}
            value={note}
            onChange={(e) => setNote(e.target.value)}
            aria-invalid={noteError ? true : undefined}
            aria-describedby={noteError ? `${id}-note-error` : undefined}
            className="w-full resize-y rounded-sm border border-line bg-bg px-3 py-2 text-[14px] leading-6 text-text hover:border-muted aria-[invalid=true]:border-loss"
          />
          {noteError && (
            <p id={`${id}-note-error`} className="text-[12px] font-medium text-loss-text">
              {noteError}
            </p>
          )}
          <div>
            <Button
              type="button"
              variant="secondary"
              disabled={saving || note.trim() === ""}
              onClick={() => void saveNote()}
            >
              {TRADE_COPY.saveNote}
            </Button>
          </div>
        </div>
      )}
      <div>
        <Button type="button" variant="primary" onClick={() => navigate("/today")}>
          {TRADE_COPY.done}
        </Button>
      </div>
    </div>
  );
}
