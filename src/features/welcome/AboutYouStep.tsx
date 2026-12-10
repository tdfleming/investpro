// Welcome step 2, "About you" (UI_SPEC §10.2): one question per card, radio groups (goals
// are checkboxes). "Continue" → `profile_save`; Rust's field errors land on their questions.
import { zodResolver } from "@hookform/resolvers/zod";
import { useId, type ReactNode } from "react";
import { Controller, useForm, useWatch, type Control } from "react-hook-form";
import { Button, Callout, Checkbox } from "../../components";
import { toAppError, type InvestorProfile } from "../../lib/types";
import { useSaveProfile } from "../plan/queries";
import {
  ABOUT_DETAIL_FIELDS,
  aboutFormSchema,
  emptyAboutForm,
  formFromProfile,
  profileFromForm,
  showReadiness,
  type AboutFormValues,
} from "./aboutSchema";
import {
  DROP20_OPTIONS,
  EXPERIENCE_OPTIONS,
  GOAL_OPTIONS,
  HORIZON_OPTIONS,
  PRIORITY_OPTIONS,
  WELCOME_COPY,
} from "./welcomeCopy";

type RadioName = Exclude<keyof AboutFormValues, "goals">;

/** A question card: `<fieldset>` + `<legend>`, error under it and wired to the group. */
function QuestionCard({
  legend,
  error,
  errorId,
  hint,
  children,
}: {
  legend: string;
  error?: string;
  errorId: string;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <fieldset
      aria-invalid={error ? true : undefined}
      aria-describedby={error ? errorId : undefined}
      className={
        error
          ? "flex flex-col gap-2 rounded-md border border-loss-line bg-s1 p-4"
          : "flex flex-col gap-2 rounded-md border border-line bg-s1 p-4"
      }
    >
      <legend className="float-left mb-1 w-full text-[14px] font-semibold text-text">
        {legend}
      </legend>
      {hint && <p className="text-[12px] text-muted">{hint}</p>}
      {children}
      {error && (
        <p id={errorId} className="text-[12px] font-medium text-loss-text">
          {error}
        </p>
      )}
    </fieldset>
  );
}

function RadioQuestion({
  control,
  name,
  legend,
  options,
}: {
  control: Control<AboutFormValues>;
  name: RadioName;
  legend: string;
  options: readonly { value: string; label: string }[];
}) {
  const base = useId();
  return (
    <Controller
      control={control}
      name={name}
      render={({ field, fieldState }) => (
        <QuestionCard legend={legend} error={fieldState.error?.message} errorId={`${base}-error`}>
          {options.map((o, i) => {
            const id = `${base}-${o.value}`;
            return (
              <div key={o.value} className="flex items-center gap-2">
                <input
                  id={id}
                  type="radio"
                  name={field.name}
                  value={o.value}
                  checked={field.value === o.value}
                  onChange={() => field.onChange(o.value)}
                  onBlur={field.onBlur}
                  ref={i === 0 ? field.ref : undefined}
                  className="h-4 w-4 accent-accent"
                />
                <label htmlFor={id} className="text-[14px] text-text-2">
                  {o.label}
                </label>
              </div>
            );
          })}
        </QuestionCard>
      )}
    />
  );
}

export type AboutYouStepProps = {
  /** The saved profile, to prefill when the user comes back. */
  saved: InvestorProfile | null;
  onSaved: () => void;
  onSkip: () => void;
};

export function AboutYouStep({ saved, onSaved, onSkip }: AboutYouStepProps) {
  const base = useId();
  const save = useSaveProfile();
  const form = useForm<AboutFormValues, unknown, AboutFormValues>({
    defaultValues: saved ? formFromProfile(saved) : emptyAboutForm(),
    resolver: zodResolver(aboutFormSchema),
  });
  const { isSubmitting, errors } = form.formState;
  const emergency = useWatch({ control: form.control, name: "emergency" });
  const debt = useWatch({ control: form.control, name: "debt" });

  async function onSubmit(values: AboutFormValues) {
    const profile = profileFromForm(values);
    if (!profile) return; // the schema already requires every answer
    try {
      await save.mutateAsync(profile);
      onSaved();
    } catch (e) {
      const err = toAppError(e);
      let shown = false;
      for (const [key, message] of Object.entries(err.details ?? {})) {
        const field = ABOUT_DETAIL_FIELDS[key];
        if (field) {
          form.setError(field, { type: "server", message });
          shown = true;
        }
      }
      if (!shown) form.setError("root.server", { type: "server", message: err.message });
    }
  }

  const yesNo = [
    { value: "yes", label: WELCOME_COPY.yes },
    { value: "no", label: WELCOME_COPY.no },
  ];

  return (
    <form
      aria-label={WELCOME_COPY.aboutTitle}
      noValidate
      onSubmit={(e) => void form.handleSubmit(onSubmit)(e)}
      className="flex flex-col gap-4"
    >
      <Controller
        control={form.control}
        name="goals"
        render={({ field, fieldState }) => (
          <QuestionCard
            legend={WELCOME_COPY.goals}
            hint={WELCOME_COPY.goalsHint}
            error={fieldState.error?.message}
            errorId={`${base}-goals-error`}
          >
            {GOAL_OPTIONS.map((g, i) => (
              <Checkbox
                key={g.value}
                label={g.label}
                name={field.name}
                ref={i === 0 ? field.ref : undefined}
                checked={field.value.includes(g.value)}
                onBlur={field.onBlur}
                onChange={(e) =>
                  field.onChange(
                    e.target.checked
                      ? GOAL_OPTIONS.map((o) => o.value).filter(
                          (v) => v === g.value || field.value.includes(v),
                        )
                      : field.value.filter((v) => v !== g.value),
                  )
                }
              />
            ))}
          </QuestionCard>
        )}
      />
      <RadioQuestion
        control={form.control}
        name="horizon"
        legend={WELCOME_COPY.horizon}
        options={HORIZON_OPTIONS}
      />
      <RadioQuestion
        control={form.control}
        name="experience"
        legend={WELCOME_COPY.experience}
        options={EXPERIENCE_OPTIONS}
      />
      <RadioQuestion
        control={form.control}
        name="drop20Reaction"
        legend={WELCOME_COPY.drop20}
        options={DROP20_OPTIONS}
      />
      <RadioQuestion
        control={form.control}
        name="priority"
        legend={WELCOME_COPY.priority}
        options={PRIORITY_OPTIONS}
      />
      <RadioQuestion
        control={form.control}
        name="emergency"
        legend={WELCOME_COPY.emergency}
        options={yesNo}
      />
      <RadioQuestion
        control={form.control}
        name="debt"
        legend={WELCOME_COPY.debt}
        options={yesNo}
      />

      <div aria-live="polite">
        {showReadiness({ emergency, debt }) && (
          <Callout tone="info" data-testid="readiness-callout">
            {WELCOME_COPY.readinessCallout}
          </Callout>
        )}
      </div>

      {errors.root?.server?.message && (
        <p role="alert" className="text-[13px] text-loss-text">
          {errors.root.server.message}
        </p>
      )}

      <div className="flex flex-wrap items-center gap-2">
        <Button type="submit" variant="primary" disabled={isSubmitting}>
          {WELCOME_COPY.continue}
        </Button>
        <Button type="button" variant="ghost" onClick={onSkip} disabled={isSubmitting}>
          {WELCOME_COPY.skip}
        </Button>
      </div>
    </form>
  );
}
