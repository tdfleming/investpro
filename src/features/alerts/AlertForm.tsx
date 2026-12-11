// "New alert" / edit form (UI_SPEC §5.6 Alerts): type, symbol, value, repeat once / every
// time. react-hook-form + zod (./schema.ts); thresholds stay strings. Rust validates again
// on save and its field errors are shown on the same fields.
import { zodResolver } from "@hookform/resolvers/zod";
import { useQuery } from "@tanstack/react-query";
import { useEffect, useId } from "react";
import { Controller, useForm, useWatch } from "react-hook-form";
import { Button, Card, Field, NumberInput, Segmented, Select } from "../../components";
import { cx } from "../../components/cx";
import { positionsKey } from "../../lib/events";
import { getPositions } from "../../lib/ipc";
import { useReturnFocus } from "../../lib/useReturnFocus";
import {
  toAppError,
  type AlertKind,
  type AlertRepeat,
  type AlertRule,
  type AlertRuleInput,
} from "../../lib/types";
import { SearchBox } from "../market/SearchBox";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { KIND_LABEL, PNL_REAL_ACCOUNT } from "./alertFormat";
import { useSaveAlert } from "./queries";
import {
  ALERT_KINDS,
  alertFormSchema,
  emptyAlertForm,
  formFromRule,
  isMarketKind,
  maxDecimalsFor,
  toAlertInput,
  type AlertFormValues,
} from "./schema";

export const PORTFOLIO_OPTION = "Whole portfolio";
export const PNL_HINT =
  "Unrealized P&L of the account selected at the top of the window; switching accounts switches what this alert checks. Use a negative number for a loss.";

const KIND_OPTIONS = ALERT_KINDS.map((k) => ({ value: k, label: KIND_LABEL[k] }));

const REPEAT_OPTIONS: { value: AlertRepeat; label: string }[] = [
  { value: "once", label: "Once" },
  { value: "every_time", label: "Every time" },
];

function valueLabel(kind: AlertKind): string {
  if (kind === "pct_move") return "Move (%)";
  if (isMarketKind(kind)) return "Price";
  return "P&L ($)";
}

function valueHint(kind: AlertKind, practice: boolean): string {
  if (kind === "pct_move")
    return "Fires when the move from the previous close reaches this, up or down.";
  if (isMarketKind(kind))
    return "Compared with the last ClearStreet trade price, or the quote midpoint when there's no trade.";
  return practice ? `${PNL_REAL_ACCOUNT} ${PNL_HINT}` : PNL_HINT;
}

export type AlertFormProps = {
  /** The rule being edited; omit to create one. */
  editing?: AlertRule;
  /** Prefills a new alert (the coach's suggestion). Saved only with "Save alert". */
  suggested?: AlertRuleInput;
  /** One column, for the narrow coach dock. */
  narrow?: boolean;
  /** Closed: with the saved rule, or without one after Cancel. */
  onDone: (saved?: AlertRule) => void;
};

export function AlertForm({ editing, suggested, narrow = false, onDone }: AlertFormProps) {
  const ids = useId();
  const save = useSaveAlert();
  const session = useSessionStore((s) => s.session);
  const practice = useModeStore((s) => s.state?.money === "practice");
  const accountId = session?.state === "connected" ? session.selectedAccountId : undefined;

  const form = useForm<AlertFormValues>({
    defaultValues: editing
      ? formFromRule(editing)
      : suggested
        ? formFromRule(suggested)
        : emptyAlertForm(),
    resolver: zodResolver(alertFormSchema),
  });
  const { errors, isSubmitting } = form.formState;
  const kind = useWatch({ control: form.control, name: "kind" });
  const symbol = useWatch({ control: form.control, name: "symbol" });
  const instrumentId = useWatch({ control: form.control, name: "instrumentId" });
  const market = isMarketKind(kind);

  const positions = useQuery({
    queryKey: positionsKey(accountId),
    queryFn: getPositions,
    enabled: !market && accountId !== undefined,
  });
  const positionOptions = [
    { value: "", label: PORTFOLIO_OPTION },
    ...(positions.data ?? []).map((p) => ({ value: p.instrument_id, label: p.symbol })),
  ];
  if (instrumentId !== "" && !positionOptions.some((o) => o.value === instrumentId)) {
    positionOptions.push({ value: instrumentId, label: symbol || instrumentId });
  }

  function setInstrument(id: string, sym: string) {
    form.setValue("instrumentId", id, { shouldValidate: form.formState.isSubmitted });
    form.setValue("symbol", sym);
  }

  async function onSubmit(values: AlertFormValues) {
    try {
      onDone(await save.mutateAsync(toAlertInput(values, editing?.id)));
    } catch (e) {
      const err = toAppError(e);
      const details = err.details ?? {};
      const fieldFor: Record<string, keyof AlertFormValues> = {
        kind: "kind",
        value: "value",
        repeat: "repeat",
        instrumentId: "instrumentId",
        symbol: "instrumentId",
      };
      let shown = false;
      for (const [key, message] of Object.entries(details)) {
        const field = fieldFor[key];
        if (field) {
          form.setError(field, { message });
          shown = true;
        }
      }
      if (!shown) form.setError("root", { message: err.message });
    }
  }

  // P7-05 (UI_SPEC §9): focus moves into the form on open and back to the button that
  // opened it (New alert / Edit) on close; Esc cancels like the Cancel button.
  useReturnFocus();
  const firstFieldId = `${ids}-kind`;
  useEffect(() => {
    document.getElementById(firstFieldId)?.focus();
  }, [firstFieldId]);

  const title = editing ? "Edit alert" : "New alert";
  const symbolError = errors.instrumentId?.message;

  return (
    <Card title={title}>
      <form
        aria-label={title}
        noValidate
        onSubmit={(e) => void form.handleSubmit(onSubmit)(e)}
        onKeyDown={(e) => {
          // The symbol search uses Esc to close its popover first (it prevents default).
          if (e.key === "Escape" && !e.defaultPrevented && !isSubmitting) {
            e.preventDefault();
            onDone();
          }
        }}
        className="flex flex-col gap-4"
      >
        <div className={cx("grid grid-cols-1 gap-4", !narrow && "md:grid-cols-2")}>
          <Field label="Type" id={`${ids}-kind`} error={errors.kind?.message}>
            <Select
              options={KIND_OPTIONS}
              {...form.register("kind", {
                onChange: (e: { target: { value: string } }) => {
                  // Switching between market and P&L rules changes what "symbol" means.
                  const next = ALERT_KINDS.find((k) => k === e.target.value);
                  if (next && isMarketKind(next) !== market) setInstrument("", "");
                },
              })}
            />
          </Field>

          {market ? (
            <div className="flex flex-col gap-1.5">
              <span className="text-[12px] font-semibold text-muted" aria-hidden="true">
                Symbol
              </span>
              <SearchBox
                label="Symbol"
                placeholder="Search symbol"
                globalShortcut={false}
                className="w-full"
                onSelect={(inst) => setInstrument(inst.id, inst.symbol)}
              />
              <p className="text-[12px] text-muted" aria-live="polite">
                {symbol ? (
                  <>
                    Selected: <span className="font-num whitespace-pre text-text">{symbol}</span>
                  </>
                ) : (
                  "No symbol selected."
                )}
              </p>
              {symbolError && (
                <p role="alert" className="text-[12px] font-medium text-loss-text">
                  {symbolError}
                </p>
              )}
            </div>
          ) : (
            <Field label="Position" id={`${ids}-position`} error={symbolError}>
              <Select
                options={positionOptions}
                value={instrumentId}
                onChange={(e) => {
                  const id = e.target.value;
                  const label = positionOptions.find((o) => o.value === id)?.label ?? "";
                  setInstrument(id, id === "" ? "" : label);
                }}
              />
            </Field>
          )}

          <Controller
            control={form.control}
            name="value"
            render={({ field }) => (
              <Field
                label={valueLabel(kind)}
                id={`${ids}-value`}
                error={errors.value?.message}
                hint={valueHint(kind, practice)}
              >
                <NumberInput
                  value={field.value}
                  onChange={field.onChange}
                  onBlur={field.onBlur}
                  name={field.name}
                  ref={field.ref}
                  maxDecimals={maxDecimalsFor(kind)}
                  allowNegative={!market}
                />
              </Field>
            )}
          />

          <div className="flex flex-col gap-1.5">
            <span className="text-[12px] font-semibold text-muted" aria-hidden="true">
              Repeat
            </span>
            <Controller
              control={form.control}
              name="repeat"
              render={({ field }) => (
                <Segmented
                  ariaLabel="Repeat"
                  size="md"
                  options={REPEAT_OPTIONS}
                  value={field.value}
                  onChange={field.onChange}
                />
              )}
            />
            <p className="text-[12px] text-muted">
              Every time fires again only after the condition was false in between.
            </p>
          </div>
        </div>

        {errors.root?.message && (
          <p role="alert" className="text-[13px] font-medium text-loss-text">
            {errors.root.message}
          </p>
        )}

        <div className="flex gap-2">
          <Button type="submit" disabled={isSubmitting}>
            Save alert
          </Button>
          <Button type="button" variant="secondary" onClick={() => onDone()}>
            Cancel
          </Button>
        </div>
      </form>
    </Card>
  );
}
