// `/welcome`, the first-run flow (UI_SPEC §10.2): 1 Welcome, 2 About you, 3 My plan,
// 4 practice or real money (N2-03), then Today. Accepting the plan or saving it as a draft
// on step 3 leads to step 4. "Skip for now" (steps 2–3) goes to Today without saving
// anything (and skips step 4: money stays as Rust has it, practice on a new install).
import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Button, Callout, ErrorState, Skeleton } from "../../components";
import { toAppError } from "../../lib/types";
import { CoachDraftNote, CoachDrafting } from "../plan/CoachDraft";
import { PlanEditor } from "../plan/PlanEditor";
import { PLAN_COPY } from "../plan/planCopy";
import { useProfile } from "../plan/queries";
import { usePlanStart } from "../plan/usePlanStart";
import { AboutYouStep } from "./AboutYouStep";
import { MoneyStep } from "./MoneyStep";
import { useFirstRunStore } from "./firstRun";
import { WELCOME_COPY } from "./welcomeCopy";

type Step = 1 | 2 | 3 | 4;

const TITLES: Record<Step, string> = {
  1: WELCOME_COPY.welcomeTitle,
  2: WELCOME_COPY.aboutTitle,
  3: PLAN_COPY.title,
  4: WELCOME_COPY.moneyTitle,
};

function AboutStep({ onSaved, onSkip }: { onSaved: () => void; onSkip: () => void }) {
  const profile = useProfile();
  if (profile.isPending) return <Skeleton w="100%" h={320} />;
  if (profile.isError) {
    return <ErrorState error={toAppError(profile.error)} onRetry={() => void profile.refetch()} />;
  }
  return <AboutYouStep saved={profile.data} onSaved={onSaved} onSkip={onSkip} />;
}

function PlanStep({ onDone, onSkip }: { onDone: () => void; onSkip: () => void }) {
  const start = usePlanStart();
  const skip = (
    <Button type="button" variant="ghost" onClick={onSkip}>
      {WELCOME_COPY.skip}
    </Button>
  );
  return (
    <div className="flex flex-col gap-4">
      <p className="text-[14px] text-text-2">{PLAN_COPY.lead}</p>
      {start.state === "loading" ? (
        <Skeleton w="100%" h={320} />
      ) : start.state === "drafting" ? (
        <CoachDrafting onUseStarter={start.showTemplate}>{skip}</CoachDrafting>
      ) : start.state === "error" ? (
        <ErrorState error={start.error} onRetry={start.retry} />
      ) : start.state === "no_profile" ? (
        <>
          <Callout tone="info" title={start.message} />
          <div>{skip}</div>
        </>
      ) : (
        <>
          <CoachDraftNote draft={start.coachDraft} />
          <PlanEditor
            key={start.formKey}
            initial={start.plan}
            showSaved={false}
            onSaved={onDone}
            extraActions={skip}
          />
        </>
      )}
    </div>
  );
}

export function WelcomePage() {
  const navigate = useNavigate();
  const [step, setStep] = useState<Step>(1);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const firstRender = useRef(true);
  const setInWelcome = useFirstRunStore((s) => s.setInWelcome);

  // The safety tour waits while the welcome flow is open (UI_SPEC §10.2).
  useEffect(() => {
    setInWelcome(true);
    return () => setInWelcome(false);
  }, [setInWelcome]);

  // Each new step moves focus to its title so screen readers announce it.
  useEffect(() => {
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    headingRef.current?.focus();
  }, [step]);

  const toToday = () => navigate("/today");

  return (
    <section aria-labelledby="welcome-title" className="flex max-w-[880px] flex-col gap-4">
      <p className="text-[12px] font-semibold tracking-[0.04em] text-muted">
        {WELCOME_COPY.step(step)}
      </p>
      <h1
        id="welcome-title"
        ref={headingRef}
        tabIndex={-1}
        className="text-[22px] font-bold text-text outline-none"
      >
        {TITLES[step]}
      </h1>

      {step === 1 && (
        <div className="flex flex-col gap-4">
          <p className="max-w-[640px] text-[14px] leading-6 text-text-2">
            {WELCOME_COPY.welcomeBody}
          </p>
          <div>
            <Button variant="primary" size="lg" onClick={() => setStep(2)}>
              {WELCOME_COPY.getStarted}
            </Button>
          </div>
        </div>
      )}
      {step === 2 && <AboutStep onSaved={() => setStep(3)} onSkip={toToday} />}
      {step === 3 && <PlanStep onDone={() => setStep(4)} onSkip={toToday} />}
      {step === 4 && <MoneyStep labelledBy="welcome-title" onDone={toToday} />}
    </section>
  );
}
