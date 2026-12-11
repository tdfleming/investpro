// Suggested questions for the screen the user is on (docs/UI_SPEC.md §10.9), as chips above the
// question box. Pressing one asks it.
import { useLocation } from "react-router-dom";
import { COACH_COPY, SUGGESTED } from "./copy";
import { parseScreen } from "./screenContext";

export function Suggestions({ onAsk }: { onAsk: (question: string) => void }) {
  const { pathname } = useLocation();
  const questions = SUGGESTED[parseScreen(pathname).screen] ?? [];
  if (questions.length === 0) return null;
  return (
    <ul aria-label={COACH_COPY.suggestions} className="flex flex-wrap gap-2 px-3 pb-3">
      {questions.map((q) => (
        <li key={q}>
          <button
            type="button"
            onClick={() => onAsk(q)}
            className="rounded-pill border border-coach-line bg-coach-soft px-3 py-1.5 text-left text-[12px] text-coach-text transition-colors hover:bg-s3"
          >
            {q}
          </button>
        </li>
      ))}
    </ul>
  );
}
