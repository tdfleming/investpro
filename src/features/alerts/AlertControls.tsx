// A saved alert's status and its "Turn off" / "Delete" buttons, shared by the Alerts page and
// the coach dock's "Your alerts". Delete asks in a native dialog (Rust).
import { Badge, Button } from "../../components";
import { announce } from "../../lib/announce";
import { toAppError, type AlertRule, type AppError } from "../../lib/types";
import { alertName, statusOf } from "./alertFormat";
import { useDeleteAlert, useSaveAlert } from "./queries";
import { toggledInput } from "./schema";

export const NO_QUOTES_TEXT = "Can't get quotes";
export const NO_QUOTES_HINT =
  "ClearStreet isn't returning quotes for this symbol, so this alert can't fire. InvestPro keeps retrying.";

export function AlertStatusBadge({ rule }: { rule: AlertRule }) {
  const s = statusOf(rule);
  return (
    <span className="flex flex-wrap items-center gap-2">
      <Badge tone={s.tone}>{s.label}</Badge>
      {rule.quoteUnavailable && (
        <span className="text-[12px] text-loss-text" title={NO_QUOTES_HINT}>
          {NO_QUOTES_TEXT}
          <span className="sr-only">. {NO_QUOTES_HINT}</span>
        </span>
      )}
    </span>
  );
}

/** One per list: its error belongs to the list, not to a row. */
export function useAlertActions(onDeleted: (rule: AlertRule) => void) {
  const save = useSaveAlert();
  const del = useDeleteAlert();
  // "Keep alert" rejects with cancelled_by_user, which isn't an error to show.
  const error: AppError | undefined = [save.error, del.error]
    .filter((e) => e !== null)
    .map(toAppError)
    .find((e) => e.kind !== "cancelled_by_user");
  return {
    error,
    toggling: save.isPending,
    deleting: del.isPending,
    toggle: (rule: AlertRule) =>
      save.mutate(toggledInput(rule), {
        onSuccess: () => announce(`Alert turned ${rule.enabled ? "off" : "on"}.`),
      }),
    remove: (rule: AlertRule) =>
      del.mutate(rule.id, {
        onSuccess: () => {
          announce("Alert deleted.");
          onDeleted(rule);
        },
      }),
  };
}

export type AlertActions = ReturnType<typeof useAlertActions>;

export function AlertButtons({ rule, actions }: { rule: AlertRule; actions: AlertActions }) {
  const turn = rule.enabled ? "Turn off" : "Turn on";
  return (
    <>
      <Button
        size="sm"
        variant="ghost"
        disabled={actions.toggling}
        aria-label={`${turn} alert: ${alertName(rule)}`}
        onClick={() => actions.toggle(rule)}
      >
        {turn}
      </Button>
      <Button
        size="sm"
        variant="ghost"
        disabled={actions.deleting}
        aria-label={`Delete alert: ${alertName(rule)}`}
        onClick={() => actions.remove(rule)}
      >
        Delete
      </Button>
    </>
  );
}

export function AlertActionError({ error }: { error: AppError | undefined }) {
  if (!error) return null;
  return (
    <p role="alert" className="text-[13px] font-medium text-loss-text">
      {error.message}
    </p>
  );
}
