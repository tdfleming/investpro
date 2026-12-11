// Today: the "Finish your plan" card (UI_SPEC §10.3 item 5).
import { useNavigate } from "react-router-dom";
import { Button, Card, ErrorState, Skeleton } from "../../components";
import type { AppError, CurrentPlans } from "../../lib/types";
import { TODAY_COPY } from "./copy";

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
