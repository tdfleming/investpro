// What every coach surface shares (docs/UI_SPEC.md §10.9, §10.13): the finished answer, the
// "working" line with Stop, how an answer ended, and the way to the consent screen.
import { useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { Button, CitationChip, RichText, type ButtonProps } from "../../components";
import { coachFeedback } from "../../lib/ipc";
import { toAppError, type AppError, type CoachAnswer } from "../../lib/types";
import { FromLesson } from "../learn/FromLesson";
import { FeedbackRow } from "../omni/Feedback";
import type { CoachTurn } from "./coachStore";
import { COACH_COPY, modelName, servedByAnother } from "./copy";
import { consentTextChanged, stopCoach, turnProblem, useCoachStatus } from "./queries";

const CONSENT_PATH = "/coach/consent";

export function Disclaimer() {
  return <p className="text-[12px] text-muted">{COACH_COPY.disclaimer}</p>;
}

export function AnsweredBy({ answer }: { answer: CoachAnswer }) {
  if (!servedByAnother(answer.model, answer.servedBy)) return null;
  return (
    <p className="text-[12px] text-muted">{COACH_COPY.answeredBy(modelName(answer.servedBy))}</p>
  );
}

export function Answer({ answer }: { answer: CoachAnswer }) {
  return (
    <>
      <RichText
        text={answer.text}
        figures={answer.figures}
        citations={answer.citations}
        unverified={answer.unverified}
      />
      {answer.citations.length > 0 && (
        <ul aria-label={COACH_COPY.sources} className="flex flex-wrap gap-1.5">
          {answer.citations.map((c) => (
            <li key={c.id}>
              <CitationChip citation={c} />
            </li>
          ))}
        </ul>
      )}
      <FromLesson citations={answer.citations} />
      <AnsweredBy answer={answer} />
      <FeedbackRow
        messageId={answer.answerId}
        send={coachFeedback}
        testId="coach-feedback"
        hint={COACH_COPY.feedbackHint}
      />
      <Disclaimer />
    </>
  );
}

export function Working({ turn }: { turn: CoachTurn }) {
  const [stopping, setStopping] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  const busy = stopping || turn.stopRequested;

  async function stop() {
    if (busy) return;
    setStopping(true);
    setError(null);
    try {
      await stopCoach(turn.id);
    } catch (e) {
      setError(toAppError(e));
    } finally {
      setStopping(false);
    }
  }

  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-3">
        <span className="flex items-center gap-1" aria-hidden="true">
          {[0, 1, 2].map((i) => (
            <span
              key={i}
              className="h-1.5 w-1.5 animate-pulse rounded-pill bg-coach motion-reduce:animate-none"
              style={{ animationDelay: `${i * 150}ms` }}
            />
          ))}
        </span>
        <span className="min-w-0 flex-1 truncate text-[12px] text-muted">
          {turn.toolLabel ? COACH_COPY.lookingUp(turn.toolLabel) : COACH_COPY.thinking}
        </span>
        {turn.kind !== "term" && (
          <Button variant="ghost" size="sm" disabled={busy} onClick={() => void stop()}>
            {busy ? COACH_COPY.stopping : COACH_COPY.stop}
          </Button>
        )}
      </div>
      {error && (
        <p role="alert" className="text-[12px] text-loss-text">
          {error.message}
        </p>
      )}
    </div>
  );
}

/** "Stopped…" or what went wrong; nothing while it runs or after an answer. */
export function TurnEnd({ turn }: { turn: CoachTurn }) {
  const problem = turnProblem(turn);
  return (
    <>
      {turn.phase === "cancelled" && <p className="text-[12px] text-muted">{COACH_COPY.stopped}</p>}
      {problem && (
        <p className="text-[13px] text-loss-text" data-testid="coach-problem">
          {problem}
          {turn.error?.requestId && (
            <span className="font-num text-[12px]"> Request ID: {turn.error.requestId}</span>
          )}
        </p>
      )}
    </>
  );
}

/**
 * The coach is off: `text` and the way to the consent screen, which comes back here after. When
 * it is off because what it sends has changed, that is what it says.
 */
export function CoachOff({
  text,
  ...button
}: { text: string } & Pick<ButtonProps, "variant" | "size">) {
  const navigate = useNavigate();
  const { pathname, search } = useLocation();
  const changed = consentTextChanged(useCoachStatus().data);
  return (
    <div className="flex flex-col items-start gap-3">
      <p className="text-[14px] text-text-2">{changed ? COACH_COPY.textChanged : text}</p>
      {pathname !== CONSENT_PATH && (
        <Button
          {...button}
          onClick={() => navigate(CONSENT_PATH, { state: { from: pathname + search } })}
        >
          {changed ? COACH_COPY.review : COACH_COPY.setUp}
        </Button>
      )}
    </div>
  );
}
