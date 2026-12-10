// Pro mode check (`/settings/pro-check`, UI_SPEC §10.11, task N1-07). The questions come
// from Rust without answers (`mode_pro_check_questions`); Rust marks the answers
// (`mode_pro_check_submit`) and stores the pass. Unlimited tries.
import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Button, Callout, ErrorState, Skeleton } from "../../components";
import { modeProCheckQuestions, modeProCheckSubmit } from "../../lib/ipc";
import { toAppError, type ProCheckResult } from "../../lib/types";
import { refreshMode } from "../shell/modeStore";
import { MODE_ANCHOR } from "./ModeCard";

export const PRO_CHECK_COPY = {
  title: "Pro mode check",
  lead: "Pro mode has every order type and no Guided limits. Answer these to turn it on.",
  submit: "Check my answers",
  passed: "All correct. You can turn on Pro mode.",
  failed: (n: number) =>
    n === 1 ? "1 answer needs another look." : `${n} answers need another look.`,
  wrong: "Needs another look.",
  back: "Back to Settings",
} as const;

export const proCheckQuestionsKey = ["mode", "pro-check", "questions"] as const;

export function ProCheck() {
  const questions = useQuery({
    queryKey: proCheckQuestionsKey,
    queryFn: modeProCheckQuestions,
    staleTime: Infinity,
  });
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [result, setResult] = useState<ProCheckResult | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function submit(e: FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const next = await modeProCheckSubmit(answers);
      setResult(next);
      // A pass changes `canTurnOnPro` / `proBlockers`; Rust sends no event for it.
      if (next.passed) await refreshMode().catch(() => undefined);
    } catch (err) {
      setError(toAppError(err).message);
    } finally {
      setBusy(false);
    }
  }

  const wrong = new Set(result?.passed === false ? result.wrong : []);

  return (
    <section aria-labelledby="pro-check-title" className="flex max-w-[720px] flex-col gap-4">
      <h1 id="pro-check-title" className="text-[22px] font-bold text-text">
        {PRO_CHECK_COPY.title}
      </h1>
      <p className="text-[14px] text-text-2">{PRO_CHECK_COPY.lead}</p>

      {questions.isPending ? (
        <Skeleton w="100%" h={160} />
      ) : questions.isError ? (
        <ErrorState error={toAppError(questions.error)} onRetry={() => void questions.refetch()} />
      ) : (
        <form onSubmit={(e) => void submit(e)} className="flex flex-col gap-4" noValidate>
          {questions.data.questions.map((q, qi) => {
            const isWrong = wrong.has(q.id);
            const markId = `pro-check-wrong-${q.id}`;
            return (
              <fieldset
                key={q.id}
                aria-invalid={isWrong || undefined}
                aria-describedby={isWrong ? markId : undefined}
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
                  const id = `pro-check-${q.id}-${o.id}`;
                  return (
                    <div key={o.id} className="flex items-center gap-2">
                      <input
                        id={id}
                        type="radio"
                        name={`pro-check-${q.id}`}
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
                    {PRO_CHECK_COPY.wrong}
                  </p>
                )}
              </fieldset>
            );
          })}

          <div role="status" aria-live="polite">
            {result &&
              (result.passed ? (
                <Callout tone="info" title={PRO_CHECK_COPY.passed} />
              ) : (
                <Callout tone="loss" title={PRO_CHECK_COPY.failed(result.wrong.length)} />
              ))}
          </div>
          {error && (
            <p role="alert" className="text-[13px] text-loss-text">
              {error}
            </p>
          )}

          <div className="flex flex-wrap items-center gap-2">
            <Button type="submit" variant="primary" disabled={busy}>
              {PRO_CHECK_COPY.submit}
            </Button>
            <Link
              to={`/settings#${MODE_ANCHOR}`}
              className="inline-flex h-10 items-center rounded-sm px-4 text-[14px] font-medium text-text-2 hover:bg-s2 hover:text-text"
            >
              {PRO_CHECK_COPY.back}
            </Link>
          </div>
        </form>
      )}
    </section>
  );
}
