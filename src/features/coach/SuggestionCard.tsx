// Teal card for a coach suggestion (docs/UI_SPEC.md §10.9 "Proposal cards"). The buttons
// passed in only open the app's normal review screens.
import { useId, type ReactNode } from "react";
import { COACH_COPY } from "./copy";

export function SuggestionCard({
  title,
  actions,
  children,
}: {
  /** Caps, e.g. "SUGGESTED REBALANCE". */
  title: string;
  actions?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <section
      aria-labelledby={id}
      className="flex flex-col gap-3 rounded-md border border-coach-line bg-coach-soft p-4"
    >
      <h3 id={id} className="text-[11px] font-bold tracking-[0.06em] text-coach">
        {title}
      </h3>
      {children}
      {actions && <div className="flex flex-wrap gap-2">{actions}</div>}
      <p className="text-[12px] text-muted">{COACH_COPY.suggestOnly}</p>
      <p className="text-[12px] text-muted">{COACH_COPY.disclaimer}</p>
    </section>
  );
}
