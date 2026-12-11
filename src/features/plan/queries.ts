// Profile and plan data (IPC.md `commands/profile.rs`, `commands/plan.rs`). Plans never move
// money, so saving and accepting need no dialog; Rust validates everything again.
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import {
  planAccept,
  planGet,
  planListVersions,
  planSaveDraft,
  planTemplate,
  profileGet,
  profileSave,
} from "../../lib/ipc";
import type { CurrentPlans, InvestorProfileInput, PlanInput } from "../../lib/types";
import { planHealthKey } from "../../lib/events";
import { coachPlanDraftKey } from "../coach/queries";
import { refreshMode } from "../shell/modeStore";

/** Same key the `plan-health` event writes (IPC.md § Events). */
export { planHealthKey };

export const profileKey = ["profile"] as const;
export const planCurrentKey = ["plan", "current"] as const;
export const planVersionsKey = ["plan", "versions"] as const;
export const planTemplateKey = ["plan", "template"] as const;

export function useProfile() {
  return useQuery({ queryKey: profileKey, queryFn: () => profileGet() });
}

export function useCurrentPlans() {
  return useQuery({ queryKey: planCurrentKey, queryFn: () => planGet() });
}

export function usePlanVersions() {
  return useQuery({ queryKey: planVersionsKey, queryFn: () => planListVersions() });
}

/** The rules-based starter plan; only fetched when there's no draft or accepted plan. */
export function usePlanTemplate(enabled: boolean) {
  return useQuery({ queryKey: planTemplateKey, queryFn: () => planTemplate(), enabled });
}

/**
 * "Skip for now" / the Today "Finish your plan" card: true while no plan is accepted.
 * Undefined until `plan_get` answers.
 */
export function needsPlan(current: CurrentPlans | undefined): boolean | undefined {
  return current === undefined ? undefined : current.accepted === null;
}

export function useSaveProfile() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (profile: InvestorProfileInput) => profileSave(profile),
    onSuccess: (saved) => {
      queryClient.setQueryData(profileKey, saved);
      // The template and the coach's draft are built from the profile.
      void queryClient.invalidateQueries({ queryKey: planTemplateKey });
      queryClient.removeQueries({ queryKey: coachPlanDraftKey });
    },
  });
}

function invalidatePlans(queryClient: QueryClient) {
  void queryClient.invalidateQueries({ queryKey: planCurrentKey });
  void queryClient.invalidateQueries({ queryKey: planVersionsKey });
}

export function useSaveDraft() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (plan: PlanInput) => planSaveDraft(plan),
    onSuccess: () => invalidatePlans(queryClient),
  });
}

/** "Accept plan": `plan_save_draft` then `plan_accept` on the version it returns. */
export function useAcceptPlan() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (plan: PlanInput) => {
      const draft = await planSaveDraft(plan);
      return planAccept(draft.version, draft.createdAt);
    },
    // Also on failure: a saved draft whose accept failed is still a new draft.
    onSettled: () => invalidatePlans(queryClient),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: planHealthKey });
      // An accepted plan changes `canTurnOnPro` / `proBlockers`; Rust sends no mode event.
      void refreshMode().catch(() => undefined);
    },
  });
}
