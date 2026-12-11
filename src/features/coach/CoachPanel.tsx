// The coach's chat (docs/UI_SPEC.md §10.9): questions right, answers left. While an answer
// streams it is shown as plain text and isn't read out; the end is announced once.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { Button, CitationChip, ErrorState, RichText, Skeleton } from "../../components";
import { fmtMoney } from "../../lib/format";
import { coachFeedback } from "../../lib/ipc";
import { toAppError, type AppError, type CoachAnswer } from "../../lib/types";
import { Composer } from "../omni/Composer";
import { FeedbackRow } from "../omni/Feedback";
import { isRunning, useCoachStore, type CoachTurn } from "./coachStore";
import { COACH_COPY, SUGGESTED, modelName, servedByAnother } from "./copy";
import { askCoach, stopCoach, turnProblem, useCoachStatus } from "./queries";
import { coachContext, parseScreen } from "./screenContext";
import { nearLimit } from "./spend";

export const CONSENT_PATH = "/coach/consent";
export const SETTINGS_PATH = "/settings#coach";
const MAX_CHARS = 4000;
/** Closer to the end than this counts as "at the end" (keeps following the answer). */
const FOLLOW_PX = 48;

function Disclaimer() {
  return <p className="text-[12px] text-muted">{COACH_COPY.disclaimer}</p>;
}

export function AnsweredBy({ answer }: { answer: CoachAnswer }) {
  if (!servedByAnother(answer.model, answer.servedBy)) return null;
  return (
    <p className="text-[12px] text-muted">{COACH_COPY.answeredBy(modelName(answer.servedBy))}</p>
  );
}

function Answer({ answer }: { answer: CoachAnswer }) {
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

function Working({ turn }: { turn: CoachTurn }) {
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
        {turn.kind === "ask" && (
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

function Turn({ turn }: { turn: CoachTurn }) {
  const problem = turnProblem(turn);
  return (
    <div className="flex flex-col gap-3" data-testid="coach-turn" aria-busy={isRunning(turn)}>
      <div className="flex justify-end">
        <p
          className="max-w-[85%] rounded-[12px_12px_4px_12px] bg-omni-bubble px-3 py-2 text-[14px] break-words whitespace-pre-wrap text-text"
          data-testid="coach-question"
        >
          {turn.question}
        </p>
      </div>
      {turn.answer ? (
        <Answer answer={turn.answer} />
      ) : (
        turn.text !== "" && (
          <>
            <RichText text={turn.text} streaming />
            {!isRunning(turn) && <Disclaimer />}
          </>
        )
      )}
      {isRunning(turn) && <Working turn={turn} />}
      {turn.phase === "cancelled" && <p className="text-[12px] text-muted">{COACH_COPY.stopped}</p>}
      {problem && (
        <p className="text-[13px] text-loss-text" data-testid="coach-problem">
          {problem}
          {turn.error?.requestId && (
            <span className="font-num text-[12px]"> Request ID: {turn.error.requestId}</span>
          )}
        </p>
      )}
    </div>
  );
}

function Messages({ turns }: { turns: CoachTurn[] }) {
  const box = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const count = turns.length;

  // A new question always scrolls to the end; a growing answer only while the user is there.
  useEffect(() => {
    follow.current = true;
  }, [count]);
  useEffect(() => {
    const el = box.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [turns]);

  return (
    <div
      ref={box}
      role="log"
      // Off: a live region would read every streamed sentence. `announce()` says when it ends.
      aria-live="off"
      aria-label={COACH_COPY.conversation}
      tabIndex={0}
      onScroll={(e) => {
        const el = e.currentTarget;
        follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < FOLLOW_PX;
      }}
      className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4"
    >
      {turns.length === 0 && <p className="text-[13px] text-muted">{COACH_COPY.notSetUp}</p>}
      {turns.map((t) => (
        <Turn key={t.id} turn={t} />
      ))}
    </div>
  );
}

/** "Set up the coach" goes to the consent screen and comes back to this screen after. */
function NotSetUp() {
  const navigate = useNavigate();
  const { pathname } = useLocation();
  return (
    <div className="flex flex-col items-start gap-3 p-4" data-testid="coach-not-set-up">
      <p className="text-[14px] text-text">{COACH_COPY.notSetUp}</p>
      {pathname !== CONSENT_PATH && (
        <Button
          variant="primary"
          onClick={() => navigate(CONSENT_PATH, { state: { from: pathname } })}
        >
          {COACH_COPY.setUp}
        </Button>
      )}
    </div>
  );
}

export function CoachPanel() {
  const status = useCoachStatus();
  if (status.isPending) {
    return (
      <div className="flex flex-col gap-2 p-4" aria-busy="true">
        <Skeleton w="80%" h={20} />
        <Skeleton w="50%" h={20} />
      </div>
    );
  }
  if (!status.data) {
    return (
      <div className="p-4">
        <ErrorState error={toAppError(status.error)} onRetry={() => void status.refetch()} />
      </div>
    );
  }
  if (!status.data.enabled) return <NotSetUp />;
  return (
    <>
      {status.data.build === "mock" && (
        <p
          data-testid="fake-coach"
          className="border-b border-line bg-s2 px-4 py-2 text-[12px] text-live"
        >
          {COACH_COPY.fakeCoach}
        </p>
      )}
      <Chat spent={status.data.spent} cap={status.data.cap} capReached={status.data.capReached} />
    </>
  );
}

function Chat({ spent, cap, capReached }: { spent: string; cap: string; capReached: boolean }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const turns = useCoachStore((s) => s.turns);
  const focusSeq = useCoachStore((s) => s.focusSeq);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const busy = turns.some((t) => t.kind === "ask" && isRunning(t));
  const limitText = COACH_COPY.capReached(fmtMoney(cap));
  const suggestions = SUGGESTED[parseScreen(pathname).screen] ?? [];

  useEffect(() => {
    textareaRef.current?.focus();
  }, [focusSeq]);

  function ask(text: string) {
    void askCoach(queryClient, text, coachContext(queryClient, pathname));
  }

  return (
    <>
      <Messages turns={turns} />
      {capReached ? (
        <div className="flex flex-col items-start gap-2 border-t border-line p-3" role="status">
          <p className="text-[13px] text-live">{limitText}</p>
          <Button size="sm" onClick={() => navigate(SETTINGS_PATH)}>
            {COACH_COPY.openSettings}
          </Button>
        </div>
      ) : (
        !busy &&
        suggestions.length > 0 && (
          <ul aria-label={COACH_COPY.suggestions} className="flex flex-wrap gap-2 px-3 pb-3">
            {suggestions.map((q) => (
              <li key={q}>
                <button
                  type="button"
                  onClick={() => {
                    ask(q);
                    // The chip goes away while the coach answers: keep focus in the dock.
                    textareaRef.current?.focus();
                  }}
                  className="rounded-pill border border-coach-line bg-coach-soft px-3 py-1.5 text-left text-[12px] text-coach-text transition-colors hover:bg-s3"
                >
                  {q}
                </button>
              </li>
            ))}
          </ul>
        )
      )}
      <Composer
        textareaRef={textareaRef}
        disabled={busy || capReached}
        disabledReason={capReached ? limitText : COACH_COPY.stillAnswering}
        onSend={ask}
        label={COACH_COPY.composer}
        placeholder={COACH_COPY.composer}
        sendLabel={COACH_COPY.send}
        limit={{ max: MAX_CHARS, message: COACH_COPY.tooLong }}
        footer={
          <span className="flex flex-col gap-1 text-[12px]">
            <span className={nearLimit(spent, cap) ? "text-live" : undefined}>
              {COACH_COPY.spend(fmtMoney(spent), fmtMoney(cap))}
            </span>
            <span>{COACH_COPY.disclaimer}</span>
          </span>
        }
      />
    </>
  );
}
