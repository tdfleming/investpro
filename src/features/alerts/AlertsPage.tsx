// Alerts (`/alerts`, UI_SPEC §5.6): table of rules (SYMBOL, CONDITION, STATUS, LAST FIRED)
// and the "New alert" form. Rules are checked in Rust on every quote / portfolio poll; a
// fire sends an OS notification (Rust), announces in the live region and highlights the
// row (`useAlertFired`, mounted in the Shell). Alerts only notify: they never trade.
import { useState } from "react";
import {
  Badge,
  Button,
  Card,
  DataTable,
  EmptyState,
  ErrorState,
  Skeleton,
  type DataTableColumn,
} from "../../components";
import { announce } from "../../lib/announce";
import { toAppError, type AlertRule } from "../../lib/types";
import { AlertForm } from "./AlertForm";
import { conditionText, lastFiredText, repeatText, statusOf, subjectText } from "./alertFormat";
import { useAlertHighlights, useAlerts, useDeleteAlert, useSaveAlert } from "./queries";
import { toggledInput } from "./schema";

export const NO_QUOTES_TEXT = "Can't get quotes";
export const NO_QUOTES_HINT =
  "ClearStreet isn't returning quotes for this symbol, so this alert can't fire. InvestPro keeps retrying.";
export const NO_ALERTS_TEXT = "No alerts yet. Get notified when a price or P&L crosses a line.";
export const RUNS_WHILE_OPEN_TEXT =
  "Alerts are checked while InvestPro is running and its window is open. With tray mode off they pause while the window is minimized or hidden; turn on tray mode in Settings to keep them running in the background.";

type FormState = { mode: "closed" } | { mode: "new" } | { mode: "edit"; rule: AlertRule };

function describe(rule: AlertRule): string {
  return `${subjectText(rule)} ${conditionText(rule)}`;
}

export function AlertsPage() {
  const alerts = useAlerts();
  const save = useSaveAlert();
  const del = useDeleteAlert();
  const fired = useAlertHighlights((s) => s.fired);
  const [form, setForm] = useState<FormState>({ mode: "closed" });

  // Delete asks in a native dialog (Rust); "Keep alert" rejects with cancelled_by_user,
  // which isn't an error to show.
  const rowError = [save.error, del.error]
    .filter((e) => e !== null)
    .map(toAppError)
    .find((e) => e.kind !== "cancelled_by_user");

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
      cell: (r) => {
        const s = statusOf(r);
        return (
          <span className="flex flex-wrap items-center gap-2">
            <Badge tone={s.tone}>{s.label}</Badge>
            {r.quoteUnavailable && (
              <span className="text-[12px] text-loss-text" title={NO_QUOTES_HINT}>
                {NO_QUOTES_TEXT}
                <span className="sr-only">. {NO_QUOTES_HINT}</span>
              </span>
            )}
          </span>
        );
      },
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
            aria-label={`Edit alert: ${describe(r)}`}
            onClick={() => setForm({ mode: "edit", rule: r })}
          >
            Edit
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={save.isPending}
            aria-label={`${r.enabled ? "Turn off" : "Turn on"} alert: ${describe(r)}`}
            onClick={() =>
              save.mutate(toggledInput(r), {
                onSuccess: () => announce(`Alert turned ${r.enabled ? "off" : "on"}.`),
              })
            }
          >
            {r.enabled ? "Turn off" : "Turn on"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={del.isPending}
            aria-label={`Delete alert: ${describe(r)}`}
            onClick={() =>
              del.mutate(r.id, {
                onSuccess: () => {
                  announce("Alert deleted.");
                  if (form.mode === "edit" && form.rule.id === r.id) setForm({ mode: "closed" });
                },
              })
            }
          >
            Delete
          </Button>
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

      {rowError && (
        <p role="alert" className="text-[13px] font-medium text-loss-text">
          {rowError.message}
        </p>
      )}

      <Card flush>{body}</Card>
    </section>
  );
}
