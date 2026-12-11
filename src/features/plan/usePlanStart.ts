// Where the plan form starts (UI_SPEC §10.2 step 3): the current draft, else the accepted
// plan, else the coach's draft when the coach is on, else the rules-based template
// (`plan_template`). The coach's draft can take a minute and costs the user money: it is asked
// for once, on opening the form, and the user can go on with the template meanwhile.
import { useState } from "react";
import { toAppError, type AppError, type PlanInput, type PlanVersion } from "../../lib/types";
import { useCoachPlanDraft, useCoachStatus } from "../coach/queries";
import { useCurrentPlans, usePlanTemplate } from "./queries";

/** The coach's draft while the form shows the template; null when there is nothing to say. */
export type CoachDraftState =
  | { state: "drafting" }
  | { state: "ready"; use: () => void }
  | { state: "failed"; error: AppError; retry: () => void };

export type PlanStart =
  | { state: "loading" }
  | { state: "error"; error: AppError; retry: () => void }
  /** `plan_template` refused: there's no profile yet. */
  | { state: "no_profile"; message: string }
  /** The coach is drafting; `showTemplate` opens the form with the template now. */
  | { state: "drafting"; showTemplate: () => void }
  | {
      state: "ready";
      plan: PlanInput | PlanVersion;
      from: "draft" | "accepted" | "coach" | "template";
      coachDraft: CoachDraftState | null;
      /** Changes only when the form must start over with another plan. */
      formKey: string;
    };

export function usePlanStart(): PlanStart {
  const current = useCurrentPlans();
  const needStart = current.isSuccess && !current.data.draft && !current.data.accepted;
  const template = usePlanTemplate(needStart);

  // Decided once, so a later status read can't take the form away from someone typing in it.
  const status = useCoachStatus();
  const [coachOn, setCoachOn] = useState<boolean | null>(null);
  if (coachOn === null && !status.isLoading) setCoachOn(status.data?.enabled === true);
  // `wait`: the form opens with the coach's draft once it is there.
  const [choice, setChoice] = useState<"wait" | "template" | "coach">("wait");
  // After the template: without a profile neither can be made, and the request would be wasted.
  const coach = useCoachPlanDraft(coachOn === true && needStart && template.isSuccess);

  if (current.isPending) return { state: "loading" };
  if (current.isError) {
    return {
      state: "error",
      error: toAppError(current.error),
      retry: () => void current.refetch(),
    };
  }
  const formKey = choice === "coach" ? "coach" : "start";
  const ready = (plan: PlanInput | PlanVersion, from: "draft" | "accepted" | "template") =>
    ({ state: "ready", plan, from, coachDraft: null, formKey }) as const;
  if (current.data.draft) return ready(current.data.draft, "draft");
  if (current.data.accepted) return ready(current.data.accepted, "accepted");
  if (template.isPending || coachOn === null) return { state: "loading" };
  if (template.isError) {
    const error = toAppError(template.error);
    if (error.kind === "blocked") return { state: "no_profile", message: error.message };
    return { state: "error", error, retry: () => void template.refetch() };
  }
  if (!coachOn) return ready(template.data, "template");

  // `source` says who wrote it: Rust sends the template when the coach is off by now.
  const draft = coach.data?.plan.source === "coach" ? coach.data.plan : null;
  if (draft && choice !== "template") return { ...ready(draft, "template"), from: "coach" };
  if (choice === "wait" && coach.isFetching) {
    return { state: "drafting", showTemplate: () => setChoice("template") };
  }
  let coachDraft: CoachDraftState | null = null;
  if (draft) coachDraft = { state: "ready", use: () => setChoice("coach") };
  else if (coach.isFetching) coachDraft = { state: "drafting" };
  else if (coach.isError || coach.data?.coachError) {
    // Rust answers with the starter plan and `coachError` when the coach is on but couldn't
    // draft one (failed, over its limit, or nothing usable); a rejected call is rarer.
    coachDraft = {
      state: "failed",
      error: coach.data?.coachError ?? toAppError(coach.error),
      retry: () => {
        // The form is open by now: keep it, and offer the draft when it comes.
        setChoice("template");
        void coach.refetch();
      },
    };
  }
  return { ...ready(template.data, "template"), coachDraft };
}
