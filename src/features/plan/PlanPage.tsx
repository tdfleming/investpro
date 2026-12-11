// `/plan` (UI_SPEC §10.2 step 3 form, §10.3 route): edit the plan, save a draft, accept it,
// and see every saved version. Plans never move money, so there is no dialog.
import { Link } from "react-router-dom";
import { Callout, ErrorState, Skeleton } from "../../components";
import { CoachDraftNote, CoachDrafting } from "./CoachDraft";
import { PlanEditor } from "./PlanEditor";
import { PLAN_COPY } from "./planCopy";
import { PlanVersions } from "./PlanVersions";
import { usePlanStart } from "./usePlanStart";

export function PlanPage() {
  const start = usePlanStart();
  return (
    <section aria-labelledby="plan-title" className="flex max-w-[880px] flex-col gap-4">
      <h1 id="plan-title" className="text-[22px] font-bold text-text">
        {PLAN_COPY.title}
      </h1>
      <p className="text-[14px] text-text-2">{PLAN_COPY.lead}</p>

      {start.state === "loading" ? (
        <Skeleton w="100%" h={320} />
      ) : start.state === "drafting" ? (
        <CoachDrafting onUseStarter={start.showTemplate} />
      ) : start.state === "error" ? (
        <ErrorState error={start.error} onRetry={start.retry} />
      ) : start.state === "no_profile" ? (
        <Callout tone="info" title={start.message}>
          <Link to="/welcome" className="font-medium text-accent-text underline">
            {PLAN_COPY.answerQuestions}
          </Link>
        </Callout>
      ) : (
        <>
          {start.from === "draft" && <Callout tone="info" title={PLAN_COPY.editingDraft} />}
          <CoachDraftNote draft={start.coachDraft} />
          <PlanEditor key={start.formKey} initial={start.plan} />
        </>
      )}

      <PlanVersions />
    </section>
  );
}
