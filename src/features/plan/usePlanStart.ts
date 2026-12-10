// Where the plan form starts (UI_SPEC §10.2 step 3): the current draft, else the accepted
// plan, else the rules-based template (`plan_template`). The coach draft branch arrives with
// the coach (N5).
import { toAppError, type AppError, type PlanInput, type PlanVersion } from "../../lib/types";
import { useCurrentPlans, usePlanTemplate } from "./queries";

export type PlanStart =
  | { state: "loading" }
  | { state: "error"; error: AppError; retry: () => void }
  /** `plan_template` refused: there's no profile yet. */
  | { state: "no_profile"; message: string }
  | { state: "ready"; plan: PlanInput | PlanVersion; from: "draft" | "accepted" | "template" };

export function usePlanStart(): PlanStart {
  const current = useCurrentPlans();
  const needTemplate = current.isSuccess && !current.data.draft && !current.data.accepted;
  const template = usePlanTemplate(needTemplate);

  if (current.isPending) return { state: "loading" };
  if (current.isError) {
    return {
      state: "error",
      error: toAppError(current.error),
      retry: () => void current.refetch(),
    };
  }
  if (current.data.draft) return { state: "ready", plan: current.data.draft, from: "draft" };
  if (current.data.accepted)
    return { state: "ready", plan: current.data.accepted, from: "accepted" };
  if (template.isPending) return { state: "loading" };
  if (template.isError) {
    const error = toAppError(template.error);
    if (error.kind === "blocked") return { state: "no_profile", message: error.message };
    return { state: "error", error, retry: () => void template.refetch() };
  }
  return { state: "ready", plan: template.data, from: "template" };
}
