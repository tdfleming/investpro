// The coach's plan draft on `/welcome` step 3 and `/plan` (UI_SPEC §10.2): waiting for it, and
// what to say about it above a form that started from the template. See `usePlanStart`.
import type { ReactNode } from "react";
import { Button, Skeleton } from "../../components";
import { COACH_COPY } from "../coach/copy";
import type { CoachDraftState } from "./usePlanStart";

export function CoachDrafting({
  onUseStarter,
  children,
}: {
  onUseStarter: () => void;
  /** More buttons next to "Use the starter plan now". */
  children?: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-4" aria-busy="true">
      <p role="status" className="text-[14px] text-text">
        {COACH_COPY.planDrafting}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button onClick={onUseStarter}>{COACH_COPY.planUseStarter}</Button>
        {children}
      </div>
      <Skeleton w="100%" h={240} />
    </div>
  );
}

export function CoachDraftNote({ draft }: { draft: CoachDraftState | null }) {
  if (!draft) return null;
  return (
    <div className="flex flex-wrap items-center gap-3 rounded-md border border-coach-line bg-s1 px-4 py-3">
      <p role="status" className="text-[13px] text-text-2">
        {draft.state === "ready"
          ? COACH_COPY.planDraftReady
          : draft.state === "drafting"
            ? COACH_COPY.planStillDrafting
            : `${COACH_COPY.planDraftFailed} ${draft.error.kind === "cancelled_by_user" ? "" : draft.error.message}`.trim()}
      </p>
      {draft.state === "ready" && (
        <Button size="sm" onClick={draft.use}>
          {COACH_COPY.planUseDraft}
        </Button>
      )}
      {draft.state === "failed" && (
        <Button size="sm" onClick={draft.retry}>
          {COACH_COPY.tryAgain}
        </Button>
      )}
    </div>
  );
}
