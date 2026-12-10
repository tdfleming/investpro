// Today: the coach brief card (UI_SPEC §10.3 item 2, "Set up the coach" state only until
// the coach exists, N4) and the "Finish your plan" card (item 5).
import { useNavigate } from "react-router-dom";
import { Button, Card, ErrorState, Skeleton } from "../../components";
import type { AppError, CurrentPlans } from "../../lib/types";
import { TODAY_COPY } from "./copy";

export function CoachBriefCard() {
  const navigate = useNavigate();
  return (
    <Card title={TODAY_COPY.brief.title}>
      <div className="flex flex-col items-start gap-3">
        <p className="text-[14px] text-text-2">{TODAY_COPY.brief.off}</p>
        <Button size="sm" onClick={() => navigate("/coach/consent")}>
          {TODAY_COPY.brief.setUp}
        </Button>
        <p className="text-[12px] text-muted">{TODAY_COPY.brief.disclaimer}</p>
      </div>
    </Card>
  );
}

export type FinishPlanCardProps = {
  plans: CurrentPlans | undefined;
  isPending: boolean;
  error: AppError | null;
  onRetry: () => void;
};

/** Shown only while no plan is accepted. */
export function FinishPlanCard({ plans, isPending, error, onRetry }: FinishPlanCardProps) {
  const navigate = useNavigate();
  if (plans?.accepted) return null;
  return (
    <Card title={TODAY_COPY.plan.title}>
      {plans ? (
        <div className="flex flex-col items-start gap-3">
          <p className="text-[14px] text-text-2">{TODAY_COPY.plan.body}</p>
          <Button variant="primary" size="sm" onClick={() => navigate("/plan")}>
            {TODAY_COPY.plan.action}
          </Button>
        </div>
      ) : isPending ? (
        <div className="flex flex-col gap-3" data-testid="plan-loading">
          <Skeleton w="80%" h={14} />
          <Skeleton w={120} h={32} />
        </div>
      ) : error ? (
        <ErrorState error={error} onRetry={onRetry} />
      ) : null}
    </Card>
  );
}
