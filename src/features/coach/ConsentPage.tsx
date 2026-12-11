// `/coach/consent` (docs/UI_SPEC.md §10.10): what the coach sends, then the key and limit.
// Steps run in this order and each one is skipped when already done, so pressing the button
// again after a failure carries on from there: accept → save the key → save the limit.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { Button, Callout, Card, ErrorState, Skeleton } from "../../components";
import { announce } from "../../lib/announce";
import { compareDecimal } from "../../lib/decimal";
import { coachConsentAccept, coachUpdateSettings } from "../../lib/ipc";
import { toAppError, type CoachConsent, type CoachStatus } from "../../lib/types";
import { COACH_COPY } from "./copy";
import { KeyFields, LimitField, useKeyForm } from "./KeyFields";
import {
  applyCoachStatus,
  coachConsentKey,
  coachSettingsKey,
  consentTextChanged,
  refreshCoachStatus,
  useCoachConsentText,
  useCoachStatus,
} from "./queries";
import { parseLimit } from "./spend";

const consentCurrent = (s: CoachStatus) =>
  s.consentedVersion === s.currentConsentVersion && !s.optedOut;

/** The screen to go back to: only a path of our own, never the consent screen itself. */
function useGoBack(): () => void {
  const navigate = useNavigate();
  const location = useLocation();
  const from: unknown = (location.state as { from?: unknown } | null)?.from;
  const to =
    typeof from === "string" && from.startsWith("/") && !from.startsWith("/coach/")
      ? from
      : "/today";
  return () => navigate(to);
}

export function ConsentPage() {
  const text = useCoachConsentText();
  const status = useCoachStatus();
  if (text.data && status.data) return <Loaded text={text.data} status={status.data} />;
  const failed = text.isError ? text : status.isError ? status : null;
  return (
    <section aria-labelledby="coach-consent-title" className="flex max-w-[720px] flex-col gap-4">
      <h1 id="coach-consent-title" className="text-[22px] font-bold text-text">
        {COACH_COPY.title}
      </h1>
      {failed ? (
        <ErrorState error={toAppError(failed.error)} onRetry={() => void failed.refetch()} />
      ) : (
        <div className="flex flex-col gap-2" aria-busy="true">
          <Skeleton w="100%" h={20} />
          <Skeleton w="70%" h={20} />
        </div>
      )}
    </section>
  );
}

function List({ heading, children }: { heading: string; children: ReactNode }) {
  const id = useId();
  return (
    <div className="flex flex-col gap-2">
      <h2 id={id} className="text-[15px] font-semibold text-text">
        {heading}
      </h2>
      <ul
        aria-labelledby={id}
        className="flex list-disc flex-col gap-1 pl-5 text-[14px] text-text-2"
      >
        {children}
      </ul>
    </div>
  );
}

function Loaded({ text, status }: { text: CoachConsent; status: CoachStatus }) {
  const goBack = useGoBack();
  // Opened from Settings while the coach is on: just the text, no key and no limit. Decided
  // once, so the form doesn't turn into it between two steps.
  const [reviewOnly] = useState(status.enabled);
  return (
    <section aria-labelledby="coach-consent-title" className="flex max-w-[720px] flex-col gap-5">
      <h1 id="coach-consent-title" className="text-[22px] font-bold text-text">
        {reviewOnly ? COACH_COPY.reviewTitle : COACH_COPY.consentTitle}
      </h1>
      {!reviewOnly && consentTextChanged(status) && (
        <Callout tone="info">{COACH_COPY.textChanged}</Callout>
      )}
      <p className="text-[14px] text-text-2">{COACH_COPY.consentIntro}</p>
      <List heading={COACH_COPY.sentHeading}>
        {text.sent.map((s) => (
          <li key={s.item}>{s.detail ? `${s.item}: ${s.detail}` : s.item}</li>
        ))}
      </List>
      <List heading={COACH_COPY.neverHeading}>
        {text.neverSent.map((s) => (
          <li key={s}>{s}</li>
        ))}
      </List>
      <p className="text-[14px] text-text-2">
        {text.retentionNote} <span className="text-accent-text">{COACH_COPY.legal}</span>
      </p>
      {status.build === "mock" && <p className="text-[13px] text-muted">{COACH_COPY.mockBuild}</p>}
      {reviewOnly ? (
        <div>
          <Button onClick={goBack}>{COACH_COPY.done}</Button>
        </div>
      ) : (
        <TurnOnForm version={text.version} status={status} goBack={goBack} />
      )}
    </section>
  );
}

function TurnOnForm({
  version,
  status,
  goBack,
}: {
  version: number;
  status: CoachStatus;
  goBack: () => void;
}) {
  const queryClient = useQueryClient();
  const keyForm = useKeyForm();
  const [limit, setLimit] = useState(status.cap);
  const [limitError, setLimitError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  /** True when every step is done. */
  async function run(): Promise<boolean> {
    const cap = parseLimit(limit);
    setLimitError(cap === null ? COACH_COPY.limitRange : null);
    if (cap === null) return false;
    // Nothing is accepted before there's a key to go with it.
    if (!status.keySet && keyForm.empty) {
      await keyForm.save(); // shows "Paste your Anthropic API key."; sends nothing
      return false;
    }
    let now = status;
    if (!consentCurrent(now)) {
      try {
        now = await coachConsentAccept(version);
      } catch (e) {
        setError(toAppError(e).message);
        // Perhaps the text changed: read it again before it can be accepted.
        void queryClient.invalidateQueries({ queryKey: coachConsentKey });
        refreshCoachStatus(queryClient);
        return false;
      }
      applyCoachStatus(queryClient, now);
    }
    if (!now.keySet) {
      // Left the screen meanwhile: the key goes nowhere.
      if (!mounted.current) return false;
      const saved = await keyForm.save();
      if (!saved) return false;
      now = saved;
      applyCoachStatus(queryClient, now);
    }
    // Also when the screen is gone by now: the coach is on and must keep to the limit asked for.
    if (compareDecimal(cap, now.cap) !== 0) {
      try {
        queryClient.setQueryData(coachSettingsKey, await coachUpdateSettings({ monthlyCap: cap }));
      } catch (e) {
        const err = toAppError(e);
        setLimitError(COACH_COPY.limitNotSaved(err.details?.monthlyCap ?? err.message));
        return false;
      } finally {
        refreshCoachStatus(queryClient);
      }
    }
    return true;
  }

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    const done = await run();
    if (!mounted.current) return;
    setBusy(false);
    if (done) {
      announce(COACH_COPY.nowOn);
      goBack();
    }
  }

  return (
    <form onSubmit={(e) => void submit(e)} noValidate>
      <Card title={COACH_COPY.keyHeading}>
        <div className="flex flex-col gap-4">
          {status.keySet ? (
            <p className="text-[14px] text-text-2">{COACH_COPY.keySaved}</p>
          ) : (
            <KeyFields form={keyForm} disabled={busy} />
          )}
          <LimitField value={limit} onChange={setLimit} error={limitError} disabled={busy} />
          <div className="flex flex-col gap-1 text-[13px] text-text-2" data-testid="auto-answers">
            <p id="auto-answers-title">{COACH_COPY.autoAnswersTitle}</p>
            <ul aria-labelledby="auto-answers-title" className="list-disc pl-5">
              {COACH_COPY.autoAnswers.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </div>
          {error && (
            <p role="alert" className="text-[13px] text-loss-text">
              {error}
            </p>
          )}
          <div className="flex items-center gap-2">
            <Button type="submit" variant="primary" size="lg" disabled={busy}>
              {busy ? COACH_COPY.turningOn : COACH_COPY.turnOn}
            </Button>
            <Button
              size="lg"
              onClick={() => {
                keyForm.clear();
                goBack();
              }}
            >
              {COACH_COPY.notNow}
            </Button>
          </div>
        </div>
      </Card>
    </form>
  );
}
