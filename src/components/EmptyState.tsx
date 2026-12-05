import type { ReactNode } from "react";
import { cx } from "./cx";

export type EmptyStateProps = {
  /** One sentence, e.g. "No positions yet. Search for a symbol to place your first order." */
  text: string;
  /** One action (usually a `Button`). */
  action?: ReactNode;
  className?: string;
};

/** UI_SPEC §7 EmptyState (§5: one sentence + one action). */
export function EmptyState({ text, action, className }: EmptyStateProps) {
  return (
    <div
      className={cx(
        "flex flex-col items-center justify-center gap-3 px-6 py-10 text-center",
        className,
      )}
    >
      <p className="text-[14px] text-muted">{text}</p>
      {action}
    </div>
  );
}
