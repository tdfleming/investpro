import type { AppError } from "../lib/types";
import { Button } from "./Button";
import { cx } from "./cx";

export type ErrorStateProps = {
  error: AppError;
  onRetry: () => void;
  className?: string;
};

/** UI_SPEC §7 ErrorState (§5: message + request ID + "Retry"). */
export function ErrorState({ error, onRetry, className }: ErrorStateProps) {
  return (
    <div
      role="alert"
      className={cx(
        "flex flex-col items-start gap-3 rounded-md border border-loss-line bg-loss-soft p-4 text-[14px] text-loss-text",
        className,
      )}
    >
      <p>{error.message}</p>
      {error.requestId && (
        <p className="text-[12px] text-muted">
          Request ID:{" "}
          <span className="font-num tabular-nums text-text-2 select-all">{error.requestId}</span>
        </p>
      )}
      <Button size="sm" variant="secondary" onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}
