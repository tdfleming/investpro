// Settings → Coach (docs/UI_SPEC.md §10.10), in Guided mode. Rust keeps the key, the consent
// and the spend; "Remove key…" raises its native dialog. The key never comes back here.
import { useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";
import { Button, ErrorState, Field, Select, Skeleton } from "../../components";
import { cx } from "../../components/cx";
import { fmtMoney } from "../../lib/format";
import { coachForgetKey, coachOptOut, coachStatus } from "../../lib/ipc";
import { toAppError, type CoachSettings, type CoachStatus } from "../../lib/types";
import { clearCoachConversation } from "../coach/coachStore";
import { COACH_COPY, MODELS, ROUTES } from "../coach/copy";
import { KeyFields, LimitField, useKeyForm } from "../coach/KeyFields";
import {
  applyCoachStatus,
  consentTextChanged,
  useCoachSettings,
  useCoachStatus,
  useUpdateCoachSettings,
} from "../coach/queries";
import { nearLimit, parseLimit, spendWidth } from "../coach/spend";

export const COACH_CARD_TITLE = COACH_COPY.title;
/** `/settings#coach`: the dock's "Open Settings" goes here. */
export const COACH_ANCHOR = "coach";

export function CoachCardBody() {
  const status = useCoachStatus();
  const settings = useCoachSettings();
  const failed = status.isError ? status : settings.isError ? settings : null;
  if (failed) {
    return <ErrorState error={toAppError(failed.error)} onRetry={() => void failed.refetch()} />;
  }
  if (!status.data || !settings.data) return <Skeleton w="100%" h={48} />;
  return (
    <div className="flex flex-col gap-5">
      <StatusAndSpend status={status.data} />
      <LimitForm key={settings.data.monthlyCap} saved={settings.data.monthlyCap} />
      <Models settings={settings.data} />
      <Actions status={status.data} />
      <p className="text-[12px] text-muted">{COACH_COPY.usageHint}</p>
    </div>
  );
}

function StatusAndSpend({ status }: { status: CoachStatus }) {
  const near = nearLimit(status.spent, status.cap);
  return (
    <div className="flex flex-col gap-2">
      <p className="text-[14px] text-text" role="status">
        {COACH_COPY.status}{" "}
        <span className="font-semibold">{status.enabled ? COACH_COPY.on : COACH_COPY.off}</span>
      </p>
      <p className={cx("text-[13px]", near ? "text-live" : "text-text-2")}>
        {COACH_COPY.spend(fmtMoney(status.spent), fmtMoney(status.cap))}
      </p>
      {/* The line above says the same in words. */}
      <div aria-hidden="true" className="h-2 w-full rounded-pill bg-s3">
        <div
          data-testid="coach-spend-bar"
          className={cx("h-full rounded-pill", near ? "bg-live" : "bg-coach")}
          style={{ width: spendWidth(status.spent, status.cap) }}
        />
      </div>
    </div>
  );
}

function LimitForm({ saved }: { saved: string }) {
  const update = useUpdateCoachSettings();
  const [value, setValue] = useState(saved);
  const [error, setError] = useState<string | null>(null);

  function submit(e: FormEvent) {
    e.preventDefault();
    const monthlyCap = parseLimit(value);
    setError(monthlyCap === null ? COACH_COPY.limitRange : null);
    if (monthlyCap === null) return;
    update.mutate(
      { monthlyCap },
      {
        onError: (err) => {
          const e2 = toAppError(err);
          setError(e2.details?.monthlyCap ?? e2.message);
        },
      },
    );
  }

  return (
    <form onSubmit={submit} noValidate className="flex flex-col items-start gap-2">
      <LimitField value={value} onChange={setValue} error={error} disabled={update.isPending} />
      <Button type="submit" size="sm" disabled={update.isPending || value === saved}>
        {COACH_COPY.saveLimit}
      </Button>
    </form>
  );
}

function Models({ settings }: { settings: CoachSettings }) {
  const uid = useId();
  const update = useUpdateCoachSettings();
  return (
    <details>
      <summary className="cursor-pointer text-[14px] font-medium text-text">
        {COACH_COPY.models}
      </summary>
      <div className="mt-3 grid grid-cols-2 gap-4">
        {ROUTES.map(({ route, label, defaultModel }) => {
          const current = settings.routes[route];
          if (!current) return null;
          return (
            <Field key={route} label={COACH_COPY.modelFor(label)} id={`${uid}-${route}`}>
              <Select
                value={current.model}
                disabled={update.isPending}
                options={MODELS.map((m) => ({
                  value: m.value,
                  label:
                    m.value === defaultModel ? `${m.label} ${COACH_COPY.modelDefault}` : m.label,
                }))}
                onChange={(e) => {
                  const model = MODELS.find((m) => m.value === e.target.value)?.value;
                  if (model) update.mutate({ routes: { [route]: { ...current, model } } });
                }}
              />
            </Field>
          );
        })}
      </div>
      {update.isError && (
        <p role="alert" className="mt-2 text-[13px] text-loss-text">
          {toAppError(update.error).message}
        </p>
      )}
    </details>
  );
}

function Actions({ status }: { status: CoachStatus }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [replacing, setReplacing] = useState(false);
  const [replaced, setReplaced] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const textChanged = consentTextChanged(status);

  const openConsent = () =>
    navigate("/coach/consent", { state: { from: `/settings#${COACH_ANCHOR}` } });

  async function run(call: () => Promise<CoachStatus>) {
    setBusy(true);
    setError(null);
    setReplaced(false);
    try {
      applyCoachStatus(queryClient, await call());
      // Rust has stopped every answer and forgotten the conversation.
      clearCoachConversation();
      setReplacing(false);
    } catch (e) {
      const err = toAppError(e);
      // The safe dialog button: nothing changed, nothing to report.
      if (err.kind === "cancelled_by_user") return;
      setError(err.message);
      // The coach may be off all the same, for this run only (the message says so).
      const now = await coachStatus().catch(() => null);
      if (!now) return;
      applyCoachStatus(queryClient, now);
      if (!now.enabled) clearCoachConversation();
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-3">
      {textChanged && <p className="text-[14px] text-text-2">{COACH_COPY.textChanged}</p>}
      <div className="flex flex-wrap gap-2">
        {!status.enabled && (
          <Button onClick={openConsent}>
            {textChanged ? COACH_COPY.review : status.keySet ? COACH_COPY.turnOn : COACH_COPY.setUp}
          </Button>
        )}
        {status.enabled && (
          <Button
            disabled={busy}
            aria-expanded={replacing}
            onClick={() => {
              setReplaced(false);
              setReplacing((r) => !r);
            }}
          >
            {COACH_COPY.replaceKey}
          </Button>
        )}
        {status.keySet && (
          <Button disabled={busy} onClick={() => void run(coachForgetKey)}>
            {COACH_COPY.removeKey}
          </Button>
        )}
        {status.enabled && (
          <>
            <Button disabled={busy} onClick={() => void run(coachOptOut)}>
              {COACH_COPY.turnOff}
            </Button>
            <Button onClick={openConsent}>{COACH_COPY.review}</Button>
          </>
        )}
      </div>
      {status.enabled && replacing && (
        <ReplaceKey
          onSaved={(next) => {
            applyCoachStatus(queryClient, next);
            setReplacing(false);
            setReplaced(true);
          }}
          onCancel={() => setReplacing(false)}
        />
      )}
      {replaced && (
        <p role="status" className="text-[13px] text-text-2">
          {COACH_COPY.keyReplaced}
        </p>
      )}
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}

function ReplaceKey({
  onSaved,
  onCancel,
}: {
  onSaved: (status: CoachStatus) => void;
  onCancel: () => void;
}) {
  const form = useKeyForm();
  const [busy, setBusy] = useState(false);

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    const status = await form.save();
    setBusy(false);
    if (status) onSaved(status);
  }

  return (
    <form
      onSubmit={(e) => void submit(e)}
      noValidate
      className="flex max-w-[480px] flex-col gap-3 rounded-md border border-line p-3"
    >
      <KeyFields form={form} disabled={busy} />
      <div className="flex gap-2">
        <Button type="submit" disabled={busy}>
          {busy ? COACH_COPY.savingKey : COACH_COPY.saveKey}
        </Button>
        <Button variant="ghost" onClick={onCancel}>
          {COACH_COPY.cancel}
        </Button>
      </div>
    </form>
  );
}
