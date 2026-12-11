// Alerts (`/alerts`, UI_SPEC §5.6): table of rules (SYMBOL, CONDITION, STATUS, LAST FIRED)
// and the "New alert" form. Rules are checked in Rust on every quote / portfolio poll; a
// fire sends an OS notification (Rust), announces in the live region and highlights the
// row (`useAlertFired`, mounted in the Shell). Alerts only notify: they never trade.
import { useState } from "react";
import {
  Button,
  Card,
  DataTable,
  EmptyState,
  ErrorState,
  Skeleton,
  type DataTableColumn,
} from "../../components";
import { toAppError, type AlertRule } from "../../lib/types";
import { AlertForm } from "./AlertForm";
import { AlertActionError, AlertButtons, AlertStatusBadge, useAlertActions } from "./AlertControls";
import { alertName, conditionText, lastFiredText, repeatText, subjectText } from "./alertFormat";
import { useAlertHighlights, useAlerts } from "./queries";

export const NO_ALERTS_TEXT = "No alerts yet. Get notified when a price or P&L crosses a line.";
export const RUNS_WHILE_OPEN_TEXT =
  "Alerts are checked while InvestPro is running and its window is open. With tray mode off they pause while the window is minimized or hidden; turn on tray mode in Settings to keep them running in the background.";

type FormState = { mode: "closed" } | { mode: "new" } | { mode: "edit"; rule: AlertRule };

export function AlertsPage() {
  const alerts = useAlerts();
  const fired = useAlertHighlights((s) => s.fired);
  const [form, setForm] = useState<FormState>({ mode: "closed" });
  const actions = useAlertActions((rule) => {
    if (form.mode === "edit" && form.rule.id === rule.id) setForm({ mode: "closed" });
  });

  const columns: DataTableColumn<AlertRule>[] = [
    {
      key: "symbol",
      header: "Symbol",
      cell: (r) =>
        r.symbol ? (
          <span className="font-num font-semibold whitespace-pre text-text">{r.symbol}</span>
        ) : (
          <span className="font-semibold text-text">{subjectText(r)}</span>
        ),
    },
    {
      key: "condition",
      header: "Condition",
      cell: (r) => (
        <span>
          {conditionText(r)} <span className="text-muted">· {repeatText(r)}</span>
        </span>
      ),
    },
    {
      key: "status",
      header: "Status",
      cell: (r) => <AlertStatusBadge rule={r} />,
    },
    {
      key: "lastFired",
      header: "Last fired",
      cell: (r) => <span className="font-num tabular-nums">{lastFiredText(r)}</span>,
    },
    {
      key: "actions",
      header: "Actions",
      headerHidden: true,
      cell: (r) => (
        <div className="flex justify-end gap-1">
          <Button
            size="sm"
            variant="ghost"
            aria-label={`Edit alert: ${alertName(r)}`}
            onClick={() => setForm({ mode: "edit", rule: r })}
          >
            Edit
          </Button>
          <AlertButtons rule={r} actions={actions} />
        </div>
      ),
    },
  ];

  const newButton = (
    <Button size="sm" onClick={() => setForm({ mode: "new" })} disabled={form.mode === "new"}>
      New alert
    </Button>
  );

  let body;
  if (alerts.isPending) {
    body = (
      <div className="flex flex-col gap-2 p-4" aria-busy="true">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} w="100%" h={36} />
        ))}
      </div>
    );
  } else if (alerts.isError) {
    body = <ErrorState error={toAppError(alerts.error)} onRetry={() => void alerts.refetch()} />;
  } else if (alerts.data.length === 0) {
    body = <EmptyState text={NO_ALERTS_TEXT} action={newButton} />;
  } else {
    body = (
      <DataTable
        caption="Alert rules"
        density="comfortable"
        columns={columns}
        rows={alerts.data}
        rowKey={(r) => r.id}
        rowClassName={(r) => (fired[r.id] !== undefined ? "bg-live-soft" : undefined)}
      />
    );
  }

  return (
    <section aria-labelledby="alerts-title" className="flex max-w-[1100px] flex-col gap-4">
      <div className="flex items-center justify-between gap-4">
        <h1 id="alerts-title" className="text-[22px] font-bold text-text">
          Alerts
        </h1>
        {alerts.isSuccess && alerts.data.length > 0 && newButton}
      </div>
      <p className="text-[13px] text-muted">{RUNS_WHILE_OPEN_TEXT}</p>

      {form.mode !== "closed" && (
        <AlertForm
          key={form.mode === "edit" ? form.rule.id : "new"}
          editing={form.mode === "edit" ? form.rule : undefined}
          onDone={() => setForm({ mode: "closed" })}
        />
      )}

      <AlertActionError error={actions.error} />

      <Card flush>{body}</Card>
    </section>
  );
}
