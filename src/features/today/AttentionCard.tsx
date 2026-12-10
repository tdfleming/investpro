// Today: "Needs your attention" (UI_SPEC §10.3 item 3). The plan-health reasons as a list
// with a "Review" action. "Rebalance…" (coach, N5) and "Open lesson" (N6) come later.
import { useNavigate } from "react-router-dom";
import { Button, Card, EmptyState, ErrorState, LastUpdated, Skeleton } from "../../components";
import type { AppError, PlanHealth, PlanHealthReason } from "../../lib/types";
import { TODAY_COPY } from "./copy";
import { PLAN_HEALTH_REFRESH_MS } from "./queries";

/**
 * Where "Review" goes for a reason, or null when Guided mode has no screen for it
 * (`unknown_order`: Orders is a Pro screen; the sentence itself says "Check Orders.").
 */
export function reviewPath(reason: PlanHealthReason): string | null {
  switch (reason.kind) {
    case "position_over_limit":
    case "big_move":
    case "earnings_soon":
    case "history_short":
      return reason.instrumentId ? `/instrument/${encodeURIComponent(reason.instrumentId)}` : null;
    case "drift":
    case "cash_low":
    case "cash_high":
      return "/holdings";
    case "key_expiring":
      return "/settings";
    default:
      return null;
  }
}

export type AttentionItem = { reason: PlanHealthReason; sentence: string };

export type AttentionCardProps = {
  health: PlanHealth | undefined;
  items: readonly AttentionItem[];
  isPending: boolean;
  error: AppError | null;
  onRetry: () => void;
};

export function AttentionCard({ health, items, isPending, error, onRetry }: AttentionCardProps) {
  const navigate = useNavigate();
  return (
    <Card
      title={TODAY_COPY.attention.title}
      flush
      actions={
        health ? (
          <LastUpdated
            at={health.at}
            intervalMs={PLAN_HEALTH_REFRESH_MS}
            label={TODAY_COPY.health.checked}
          />
        ) : undefined
      }
    >
      {health ? (
        items.length === 0 ? (
          <EmptyState text={TODAY_COPY.attention.empty} />
        ) : (
          <ul className="flex flex-col">
            {items.map(({ reason, sentence }, i) => {
              const path = reviewPath(reason);
              return (
                <li
                  key={i}
                  data-kind={reason.kind}
                  className="flex items-center justify-between gap-4 border-b border-line-soft px-4 py-3 last:border-b-0"
                >
                  <p className="text-[14px] text-text-2">{sentence}</p>
                  {path && (
                    <Button
                      size="sm"
                      aria-label={`${TODAY_COPY.attention.review}: ${sentence}`}
                      onClick={() => navigate(path)}
                    >
                      {TODAY_COPY.attention.review}
                    </Button>
                  )}
                </li>
              );
            })}
          </ul>
        )
      ) : isPending ? (
        <div className="flex flex-col gap-2 p-4" data-testid="attention-loading">
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} w="100%" h={28} />
          ))}
        </div>
      ) : error ? (
        <div className="p-4">
          <ErrorState error={error} onRetry={onRetry} />
        </div>
      ) : null}
    </Card>
  );
}
