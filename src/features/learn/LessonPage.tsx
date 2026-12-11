// One lesson (`/learn/:lessonId`, UI_SPEC §10.15, task N6-01): the body in the restricted
// renderer (§10.12), a short check, "Mark as done" (Rust marks the answers) and "Ask the coach
// about this lesson". That button only opens the dock: the dock sends the lesson id with each
// question (`coachContext` reads it from the path) and nothing is asked by itself.
import { useState, type FormEvent } from "react";
import { Link, useParams } from "react-router-dom";
import { Button, Callout, ErrorState, RichText, Skeleton } from "../../components";
import { toAppError, type Lesson, type LessonMarkDoneResult } from "../../lib/types";
import { openCoachDock, useCoachEnabled } from "../coach/queries";
import { LEARN_COPY } from "./copy";
import { DoneMark } from "./LearnPage";
import { useLesson, useMarkDone } from "./queries";

const BACK_LINK =
  "inline-flex items-center text-[13px] font-medium text-accent-text hover:underline";

export function LessonPage() {
  const { lessonId = "" } = useParams();
  const lesson = useLesson(lessonId);

  return (
    <section aria-labelledby="lesson-title" className="flex max-w-[720px] flex-col gap-6">
      <Link to="/learn" className={BACK_LINK}>
        {LEARN_COPY.allLessons}
      </Link>
      {lesson.data ? (
        <LessonBody key={lesson.data.id} lesson={lesson.data} />
      ) : lesson.isPending ? (
        <div className="flex flex-col gap-3" data-testid="lesson-loading">
          <Skeleton w="60%" h={28} />
          <Skeleton w="20%" h={14} />
          <Skeleton w="100%" h={160} />
        </div>
      ) : lesson.isError ? (
        <>
          <h1 id="lesson-title" className="text-[22px] font-bold text-text">
            {LEARN_COPY.title}
          </h1>
          <ErrorState error={toAppError(lesson.error)} onRetry={() => void lesson.refetch()} />
        </>
      ) : null}
    </section>
  );
}

function LessonBody({ lesson }: { lesson: Lesson }) {
  const coachOn = useCoachEnabled();
  const markDone = useMarkDone(lesson.id);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [result, setResult] = useState<LessonMarkDoneResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const done = lesson.done || result?.done === true;
  const wrong = new Set(result?.done === false ? result.wrong : []);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setError(null);
    try {
      setResult(await markDone.mutateAsync(answers));
    } catch (err) {
      setError(toAppError(err).message);
    }
  }

  return (
    <>
      <header className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center gap-3">
          <h1 id="lesson-title" className="text-[22px] font-bold text-text">
            {lesson.title}
          </h1>
          {done && <DoneMark />}
        </div>
        <p className="text-[13px] text-muted">{LEARN_COPY.minutes(lesson.minutes)}</p>
      </header>

      <RichText text={lesson.body} className="text-[15px] leading-6 text-text" />

      <form
        onSubmit={(e) => void submit(e)}
        noValidate
        aria-labelledby={lesson.quiz.length > 0 ? "lesson-quiz-title" : undefined}
        className="flex flex-col gap-4"
      >
        {lesson.quiz.length > 0 && (
          <h2 id="lesson-quiz-title" className="text-[15px] font-semibold text-text">
            {LEARN_COPY.quizTitle}
          </h2>
        )}
        {lesson.quiz.map((q, qi) => {
          const isWrong = wrong.has(q.id);
          const markId = `lesson-wrong-${q.id}`;
          return (
            <fieldset
              key={q.id}
              aria-invalid={isWrong || undefined}
              aria-describedby={isWrong ? markId : undefined}
              data-testid={`quiz-${q.id}`}
              className={
                isWrong
                  ? "flex flex-col gap-2 rounded-md border border-loss-line bg-s1 p-4"
                  : "flex flex-col gap-2 rounded-md border border-line bg-s1 p-4"
              }
            >
              <legend className="float-left mb-1 w-full text-[14px] font-semibold text-text">
                {qi + 1}. {q.text}
              </legend>
              {q.options.map((o) => {
                const id = `lesson-${q.id}-${o.id}`;
                return (
                  <div key={o.id} className="flex items-center gap-2">
                    <input
                      id={id}
                      type="radio"
                      name={`lesson-${q.id}`}
                      value={o.id}
                      checked={answers[q.id] === o.id}
                      onChange={() => setAnswers((a) => ({ ...a, [q.id]: o.id }))}
                      className="h-4 w-4 accent-accent"
                    />
                    <label htmlFor={id} className="text-[14px] text-text-2">
                      {o.text}
                    </label>
                  </div>
                );
              })}
              {isWrong && (
                <p id={markId} className="text-[13px] text-loss-text">
                  {LEARN_COPY.wrong}
                </p>
              )}
            </fieldset>
          );
        })}

        <div role="status" aria-live="polite">
          {result &&
            (result.done ? (
              <Callout tone="info" title={LEARN_COPY.lessonDone} />
            ) : (
              <Callout tone="loss" title={LEARN_COPY.failed(result.wrong.length)} />
            ))}
        </div>
        {error && (
          <p role="alert" className="text-[13px] text-loss-text">
            {error}
          </p>
        )}

        <div className="flex flex-wrap items-center gap-2">
          <Button type="submit" variant="primary" disabled={markDone.isPending}>
            {markDone.isPending ? LEARN_COPY.marking : LEARN_COPY.markDone}
          </Button>
          {coachOn && (
            <Button type="button" onClick={openCoachDock}>
              {LEARN_COPY.askCoach}
            </Button>
          )}
        </div>
      </form>
    </>
  );
}
