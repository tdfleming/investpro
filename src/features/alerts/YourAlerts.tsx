// "Your alerts" in the coach dock (docs/UI_SPEC.md §10.9): the only place in Guided mode to see,
// turn off or delete a saved alert. Alerts run without the coach, so this never depends on it
// and makes no coach call.
import { useRef } from "react";
import { ErrorState, Skeleton } from "../../components";
import { cx } from "../../components/cx";
import { toAppError, type AlertRule } from "../../lib/types";
import { AlertActionError, AlertButtons, AlertStatusBadge, useAlertActions } from "./AlertControls";
import { useModeStore } from "../shell/modeStore";
import { conditionText, isPnlKind, PNL_REAL_ACCOUNT, repeatText, subjectText } from "./alertFormat";
import { NO_ALERTS_TEXT, RUNS_WHILE_OPEN_TEXT } from "./AlertsPage";
import { useAlertHighlights, useAlerts } from "./queries";

export const YOUR_ALERTS = "Your alerts";

export function YourAlerts({ onDeleted }: { onDeleted: (rule: AlertRule) => void }) {
  const alerts = useAlerts();
  const fired = useAlertHighlights((s) => s.fired);
  const practice = useModeStore((s) => s.state?.money === "practice");
  const headingRef = useRef<HTMLHeadingElement>(null);
  const actions = useAlertActions((rule) => {
    // The pressed button goes away with its row.
    headingRef.current?.focus();
    onDeleted(rule);
  });
  return (
    <section
      aria-labelledby="your-alerts"
      className="flex flex-col gap-3 border-t border-line-soft pt-4"
    >
      <h3
        id="your-alerts"
        ref={headingRef}
        tabIndex={-1}
        className="text-[15px] font-semibold text-text outline-none"
      >
        {YOUR_ALERTS}
      </h3>
      <AlertActionError error={actions.error} />
      {alerts.isPending && (
        <div className="flex flex-col gap-2" aria-busy="true" data-testid="your-alerts-loading">
          <Skeleton w="100%" h={36} />
          <Skeleton w="100%" h={36} />
        </div>
      )}
      {/* A failed re-read keeps the last list below it. */}
      {alerts.isError && (
        <ErrorState error={toAppError(alerts.error)} onRetry={() => void alerts.refetch()} />
      )}
      {alerts.data?.length === 0 && <p className="text-[13px] text-muted">{NO_ALERTS_TEXT}</p>}
      {alerts.data && alerts.data.length > 0 && (
        <ul aria-labelledby="your-alerts" className="flex flex-col divide-y divide-line-soft">
          {alerts.data.map((rule) => (
            <li
              key={rule.id}
              className={cx(
                "flex flex-col gap-1.5 py-2.5",
                fired[rule.id] !== undefined && "bg-live-soft",
              )}
            >
              <p className="text-[13px] break-words text-text-2">
                {/* Symbols keep their exact spacing (CLAUDE.md rule 6). */}
                <span
                  className={cx(
                    "font-semibold text-text",
                    rule.symbol && "font-num whitespace-pre",
                  )}
                >
                  {subjectText(rule)}
                </span>{" "}
                {conditionText(rule)} <span className="text-muted">· {repeatText(rule)}</span>
              </p>
              {practice && isPnlKind(rule.kind) && (
                <p className="text-[12px] text-live">{PNL_REAL_ACCOUNT}</p>
              )}
              <div className="flex flex-wrap items-center justify-between gap-2">
                <AlertStatusBadge rule={rule} />
                <span className="flex gap-1">
                  <AlertButtons rule={rule} actions={actions} />
                </span>
              </div>
            </li>
          ))}
        </ul>
      )}
      <p className="text-[12px] text-muted">{RUNS_WHILE_OPEN_TEXT}</p>
    </section>
  );
}
