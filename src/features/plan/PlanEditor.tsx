// The plan form (UI_SPEC §10.2 step 3): used by `/welcome` step 3 and by `/plan`.
// react-hook-form + zod (./planSchema.ts) mirror Rust's `validate_plan`; Rust validates again
// on save and its `details` land on the same fields. Percents stay strings throughout.
import { zodResolver } from "@hookform/resolvers/zod";
import { useId, useState, type ReactNode } from "react";
import { Controller, useForm, useWatch, type UseFormReturn } from "react-hook-form";
import {
  Badge,
  Button,
  Callout,
  Card,
  Checkbox,
  Field,
  NumberInput,
  Segmented,
  Term,
  TextInput,
} from "../../components";
import { toAppError, type AppError, type PlanInput, type PlanVersion } from "../../lib/types";
import { Disclaimer } from "../coach/CoachParts";
import { PLAN_COPY, WONT_DO_LABEL, WONT_DO_TERM } from "./planCopy";
import {
  formFromPlan,
  isPct,
  PLAN_DETAIL_FIELDS,
  planFormSchema,
  planFromForm,
  WONT_DO,
  type PlanFieldPath,
  type PlanFormValues,
} from "./planSchema";
import { useAcceptPlan, useSaveDraft } from "./queries";

export type PlanSaveKind = "accepted" | "draft";

/**
 * Puts Rust's `validation` details on their fields (IPC.md `plan_save_draft` keys). Anything
 * without a field (another kind, or a key the form doesn't show) becomes the form message.
 */
export function applyPlanErrors(form: UseFormReturn<PlanFormValues>, err: AppError): void {
  const leftovers: string[] = [];
  let shown = false;
  for (const [key, message] of Object.entries(err.details ?? {})) {
    const field = (PLAN_DETAIL_FIELDS as Partial<Record<string, PlanFieldPath>>)[key];
    if (field) {
      form.setError(field, { type: "server", message });
      shown = true;
    } else {
      leftovers.push(message);
    }
  }
  if (!shown || leftovers.length > 0) {
    form.setError("root.server", {
      type: "server",
      message: leftovers.length > 0 ? leftovers.join(" ") : err.message,
    });
  }
}

/** Width of one mix-bar segment: the percent string itself, never parsed (CLAUDE.md rule 3). */
function segmentWidth(pct: string): string {
  return isPct(pct) ? `min(${pct.trim()}%, 100%)` : "0%";
}

function MixBar({ form }: { form: UseFormReturn<PlanFormValues> }) {
  const mix = useWatch({ control: form.control, name: "targetMix" });
  const segments = [
    { key: "core", label: PLAN_COPY.core, pct: mix.corePct, cls: "bg-accent" },
    { key: "companies", label: PLAN_COPY.companies, pct: mix.companiesPct, cls: "bg-chart-line" },
    { key: "cash", label: PLAN_COPY.cash, pct: mix.cashPct, cls: "bg-muted" },
  ];
  return (
    <div className="flex flex-col gap-2">
      <div
        aria-hidden="true"
        data-testid="mix-bar"
        className="flex h-3 w-full overflow-hidden rounded-pill border border-line bg-bg"
      >
        {segments.map((s) => (
          <div key={s.key} className={s.cls} style={{ width: segmentWidth(s.pct) }} />
        ))}
      </div>
      {/* Labels, so the bar never relies on colour alone (UI_SPEC §10.3). */}
      <ul
        aria-label={PLAN_COPY.mixBarLabel}
        className="flex flex-wrap gap-x-4 gap-y-1 text-[12px] text-muted"
      >
        {segments.map((s) => (
          <li key={s.key} className="inline-flex items-center gap-1.5">
            <span aria-hidden="true" className={`inline-block h-2 w-2 rounded-pill ${s.cls}`} />
            {s.label}{" "}
            <span className="font-num text-text-2">{isPct(s.pct) ? `${s.pct.trim()}%` : "—"}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function PctField({
  form,
  name,
  label,
  id,
}: {
  form: UseFormReturn<PlanFormValues>;
  name:
    | "targetMix.corePct"
    | "targetMix.companiesPct"
    | "targetMix.cashPct"
    | "limits.positionLimitPct"
    | "limits.hardCeilingPct"
    | "limits.coolOffOverPct";
  label: string;
  id: string;
}) {
  return (
    <Controller
      control={form.control}
      name={name}
      render={({ field, fieldState }) => {
        const error = fieldState.error?.message;
        const errorId = `${id}-error`;
        // Like `Field`, plus a "%" suffix inside the input (Field takes one child only).
        return (
          <div className="flex flex-col gap-1.5">
            <label htmlFor={id} className="text-[12px] font-semibold text-muted">
              {label}
              <span className="sr-only"> (percent)</span>
            </label>
            <div className="relative">
              <NumberInput
                id={id}
                name={field.name}
                ref={field.ref}
                value={field.value}
                onChange={field.onChange}
                onBlur={field.onBlur}
                maxDecimals={2}
                aria-invalid={error ? true : undefined}
                aria-describedby={error ? errorId : undefined}
                className="pr-8"
              />
              <span
                aria-hidden="true"
                className="pointer-events-none absolute inset-y-0 right-3 flex items-center text-[13px] text-muted"
              >
                %
              </span>
            </div>
            {error && (
              <p id={errorId} className="text-[12px] font-medium text-loss-text">
                {error}
              </p>
            )}
          </div>
        );
      }}
    />
  );
}

export type PlanEditorProps = {
  /** Where the form starts: the current draft, the accepted plan, or the template. */
  initial: PlanInput | PlanVersion;
  /** Called after a successful save; the editor keeps the saved values. */
  onSaved?: (kind: PlanSaveKind, saved: PlanVersion) => void;
  /** Extra controls after the two save buttons (the welcome flow's "Skip for now"). */
  extraActions?: ReactNode;
  /** Show the success message inside the editor (the `/plan` screen). Default true. */
  showSaved?: boolean;
};

export function PlanEditor({ initial, onSaved, extraActions, showSaved = true }: PlanEditorProps) {
  const ids = useId();
  const form = useForm<PlanFormValues, unknown, PlanFormValues>({
    defaultValues: formFromPlan(initial),
    resolver: zodResolver(planFormSchema),
  });
  const { errors, isSubmitting, isDirty } = form.formState;
  const saveDraft = useSaveDraft();
  const accept = useAcceptPlan();
  const [saved, setSaved] = useState<PlanSaveKind | null>(null);
  const [source, setSource] = useState<PlanInput["source"]>(initial.source);

  function submit(kind: PlanSaveKind) {
    return form.handleSubmit(async (values) => {
      setSaved(null);
      // Any edit makes it the user's plan; an untouched template or coach draft keeps its source.
      const plan = planFromForm(values, isDirty ? "user" : source);
      try {
        const result =
          kind === "accepted" ? await accept.mutateAsync(plan) : await saveDraft.mutateAsync(plan);
        setSource(result.source);
        form.reset(formFromPlan(result));
        setSaved(kind);
        onSaved?.(kind, result);
      } catch (e) {
        applyPlanErrors(form, toAppError(e));
      }
    });
  }

  const badge =
    source === "template"
      ? PLAN_COPY.badgeTemplate
      : source === "coach"
        ? PLAN_COPY.badgeCoach
        : null;
  const summary = useWatch({ control: form.control, name: "summary" });
  const reviewEvery = useWatch({ control: form.control, name: "reviewEvery" });
  const mixError = errors.root?.mix?.message;
  const formError = errors.root?.server?.message;
  const hasFieldErrors = Object.keys(errors).some((k) => k !== "root");

  return (
    <form
      aria-label={PLAN_COPY.title}
      noValidate
      onSubmit={(e) => void submit("accepted")(e)}
      className="flex flex-col gap-4"
    >
      {badge && (
        <div className="flex flex-col items-start gap-2">
          <Badge tone={source === "coach" ? "outline" : "info"}>{badge}</Badge>
          {source === "coach" && <Disclaimer />}
        </div>
      )}

      <Card title={PLAN_COPY.mixTitle}>
        <div className="flex flex-col gap-4">
          <p className="text-[13px] text-muted">
            <Term termId="fund">{PLAN_COPY.mixHintTerm}</Term>
            {PLAN_COPY.mixHintRest}
          </p>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
            <PctField
              form={form}
              name="targetMix.corePct"
              label={PLAN_COPY.core}
              id={`${ids}-core`}
            />
            <PctField
              form={form}
              name="targetMix.companiesPct"
              label={PLAN_COPY.companies}
              id={`${ids}-companies`}
            />
            <PctField
              form={form}
              name="targetMix.cashPct"
              label={PLAN_COPY.cash}
              id={`${ids}-cash`}
            />
          </div>
          <MixBar form={form} />
          {mixError && (
            <p role="alert" className="text-[12px] font-medium text-loss-text">
              {mixError}
            </p>
          )}
        </div>
      </Card>

      <Card title={PLAN_COPY.limitsTitle}>
        <div className="flex flex-col gap-4">
          <div className="grid grid-cols-1 gap-4 md:grid-cols-3">
            <PctField
              form={form}
              name="limits.positionLimitPct"
              label={PLAN_COPY.positionLimit}
              id={`${ids}-position`}
            />
            <PctField
              form={form}
              name="limits.hardCeilingPct"
              label={PLAN_COPY.hardCeiling}
              id={`${ids}-ceiling`}
            />
            <PctField
              form={form}
              name="limits.coolOffOverPct"
              label={PLAN_COPY.coolOff}
              id={`${ids}-cooloff`}
            />
          </div>
          <p className="text-[12px] text-muted">{PLAN_COPY.limitsHint}</p>
          {errors.limits?.driftBandPct?.message && (
            // Not on screen in §10.2 (kept from the template); shown here if Rust refuses it.
            <p role="alert" className="text-[12px] font-medium text-loss-text">
              {errors.limits.driftBandPct.message}
            </p>
          )}
        </div>
      </Card>

      <Card title={PLAN_COPY.reviewTitle}>
        <Segmented
          ariaLabel={PLAN_COPY.reviewTitle}
          size="md"
          value={reviewEvery}
          onChange={(v) => form.setValue("reviewEvery", v, { shouldDirty: true })}
          options={[
            { value: "month", label: PLAN_COPY.month },
            { value: "quarter", label: PLAN_COPY.quarter },
          ]}
        />
      </Card>

      <Card title={PLAN_COPY.wontTitle}>
        <fieldset className="flex flex-col gap-2" aria-describedby={`${ids}-wont-hint`}>
          <legend className="sr-only">{PLAN_COPY.wontTitle}</legend>
          {WONT_DO.map((item) => {
            const term = WONT_DO_TERM[item];
            return (
              <Checkbox
                key={item}
                checked
                disabled
                readOnly
                label={
                  term ? <Term termId={term}>{WONT_DO_LABEL[item]}</Term> : WONT_DO_LABEL[item]
                }
              />
            );
          })}
          <p id={`${ids}-wont-hint`} className="text-[12px] text-muted">
            {PLAN_COPY.wontHint}
          </p>
        </fieldset>
      </Card>

      <Card title={PLAN_COPY.summaryTitle}>
        <div className="flex flex-col gap-4">
          <Field label={PLAN_COPY.planName} id={`${ids}-title`} error={errors.title?.message}>
            <TextInput maxLength={200} {...form.register("title")} />
          </Field>
          <Field
            label={PLAN_COPY.summaryTitle}
            id={`${ids}-summary`}
            error={errors.summary?.message}
            hint={PLAN_COPY.summaryCount([...summary].length)}
          >
            <textarea
              rows={8}
              {...form.register("summary")}
              className="min-h-40 w-full resize-y rounded-sm border border-line bg-bg px-3 py-2 text-[14px] leading-6 text-text hover:border-muted aria-[invalid=true]:border-loss"
            />
          </Field>
        </div>
      </Card>

      <div role="status" aria-live="polite">
        {showSaved && saved === "accepted" && <Callout tone="info" title={PLAN_COPY.accepted} />}
        {showSaved && saved === "draft" && <Callout tone="info" title={PLAN_COPY.draftSaved} />}
      </div>
      {(formError ?? (hasFieldErrors || mixError)) && (
        <p role="alert" className="text-[13px] text-loss-text">
          {formError ?? PLAN_COPY.fixFields}
        </p>
      )}

      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" variant="primary" disabled={isSubmitting}>
          {PLAN_COPY.accept}
        </Button>
        <Button
          type="button"
          variant="secondary"
          disabled={isSubmitting}
          onClick={(e) => void submit("draft")(e)}
        >
          {PLAN_COPY.saveDraft}
        </Button>
        {extraActions}
      </div>
    </form>
  );
}
