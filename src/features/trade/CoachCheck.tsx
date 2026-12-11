// UI_SPEC §10.6 step 5, "Coach check": Rust's facts from the plan, at once, then the coach's
// note under them. The note is extra: it never disables or delays Next (that depends on the
// plan alone). Each note costs the user money, so it is asked for when the user comes to this
// step, once per plan id. A plan replaced while this is open (Back from step 6, an account
// switch, a reconnect) is only sent when the user asks.
import { useEffect, useId, useRef, useState } from "react";
import { Button } from "../../components";
import { announce } from "../../lib/announce";
import type { GuidedOrderPlan } from "../../lib/types";
import { Answer, CoachOff } from "../coach/CoachParts";
import { COACH_COPY } from "../coach/copy";
import { consentTextChanged, useCoachStatus, usePretradeReview } from "../coach/queries";
import { TRADE_COPY } from "./copy";
import { FactList } from "./FactList";

export function CoachCheck({ plan, name }: { plan: GuidedOrderPlan | undefined; name: string }) {
  const [askFor, setAskFor] = useState(plan?.planId);
  if (askFor === undefined && plan) setAskFor(plan.planId);
  if (!plan) return null;
  return (
    <div className="flex flex-col gap-4">
      {plan.facts.length > 0 ? (
        <FactList facts={plan.facts} name={name} />
      ) : (
        <p className="text-[14px] text-text-2">{TRADE_COPY.noFacts}</p>
      )}
      {/* A blocked plan can't be sent, so there is nothing to pay a note for. */}
      {plan.blocks.length === 0 && (
        <CoachNote
          planId={plan.planId}
          ask={askFor === plan.planId}
          onAsk={() => setAskFor(plan.planId)}
        />
      )}
    </div>
  );
}

function CoachNote({ planId, ask, onAsk }: { planId: string; ask: boolean; onAsk: () => void }) {
  const titleId = useId();
  const status = useCoachStatus();
  const on = status.data?.enabled === true;
  const review = usePretradeReview(planId, on && ask);
  const answer = review.data?.answer;

  const waited = useRef(false);
  useEffect(() => {
    if (waited.current && answer) announce(COACH_COPY.answered);
    waited.current = review.isFetching;
  }, [answer, review.isFetching]);

  if (status.isPending) return null;
  if (on && answer) {
    return (
      <section
        aria-labelledby={titleId}
        data-testid="coach-note"
        className="flex flex-col gap-3 rounded-md border border-coach-line bg-s1 p-4"
      >
        <h3 id={titleId} className="text-[15px] font-semibold text-text">
          {COACH_COPY.checkTitle}
        </h3>
        <Answer answer={answer} />
      </section>
    );
  }
  if (on && !ask && !review.data && !review.isFetching) {
    return (
      <div className="flex flex-wrap items-center gap-3">
        <p className="text-[13px] text-muted">{COACH_COPY.checkReplaced}</p>
        <Button size="sm" onClick={onAsk}>
          {COACH_COPY.checkAsk}
        </Button>
      </div>
    );
  }
  const coachError = review.data?.coachError;
  return (
    <div className="flex flex-col gap-3">
      <p role="status" className="text-[13px] text-muted">
        {on && review.isFetching ? COACH_COPY.checkLoading : COACH_COPY.checkUnavailable}
        {/* `blocked`: over the monthly limit, which the user can change. */}
        {on && coachError?.kind === "blocked" && ` ${coachError.message}`}
      </p>
      {consentTextChanged(status.data) && (
        <>
          <CoachOff text={COACH_COPY.textChanged} size="sm" />
          <p className="text-[12px] text-muted">{COACH_COPY.checkReviewLeaves}</p>
        </>
      )}
    </div>
  );
}
