import { useQuery } from "@tanstack/react-query";
import {
  createContext,
  useContext,
  useEffect,
  useId,
  useState,
  type FocusEvent,
  type ReactNode,
} from "react";
import { learnGlossary } from "../lib/ipc";
import { cx } from "./cx";

export const GLOSSARY_QUERY_KEY = ["learn", "glossary"] as const;

/** The shipped glossary (`learn_glossary`). Static for the whole run, so fetched once. */
export function useGlossary() {
  return useQuery({
    queryKey: GLOSSARY_QUERY_KEY,
    queryFn: () => learnGlossary(),
    staleTime: Infinity,
    gcTime: Infinity,
  });
}

/** Asks the coach about a glossary term; `term` is its display name. */
export type AskCoachAboutTerm = (termId: string, term: string) => void;

/**
 * "Ask the coach about this" for every `Term` on screen. The Shell provides it only while the
 * coach is enabled in Guided mode (N4-05); `null` hides the button.
 */
export const TermCoachContext = createContext<AskCoachAboutTerm | null>(null);

/**
 * "Read more" for every `Term` on screen: opens the linked lesson. The Shell provides it in
 * Guided mode (N6), where `/learn/:lessonId` exists; `null` hides the button.
 */
export const TermLessonContext = createContext<((lessonId: string) => void) | null>(null);

export type TermProps = {
  /** Glossary id, e.g. "pe-ratio". */
  termId: string;
  /** Text shown in the sentence; defaults to the glossary's `term`. */
  children?: ReactNode;
  /** "Read more": shown only when the term links a lesson; overrides `TermLessonContext`. */
  onReadMore?: (lessonId: string) => void;
  /** "Ask the coach about this": overrides `TermCoachContext`; pass only while it's enabled. */
  onAskCoach?: AskCoachAboutTerm;
  className?: string;
};

/**
 * UI_SPEC §10.16 glossary chip: the term with a 1 px dotted `--muted` underline, focusable,
 * showing the static `short` definition on hover and on focus (max 320 px, `--s3`). Esc
 * closes it. Screen readers get the definition as the term's description
 * (`aria-describedby`, which works while the tooltip is hidden). Not a button: it opens
 * nothing. An id that isn't in the glossary (or a glossary that hasn't loaded) renders the
 * text plainly.
 */
export function Term({
  termId,
  children,
  onReadMore: onReadMoreProp,
  onAskCoach: onAskCoachProp,
  className,
}: TermProps) {
  const shellAskCoach = useContext(TermCoachContext);
  const onAskCoach = onAskCoachProp ?? shellAskCoach;
  const shellReadMore = useContext(TermLessonContext);
  const onReadMore = onReadMoreProp ?? shellReadMore;
  const { data } = useGlossary();
  const entry = data?.find((t) => t.id === termId);
  const tipId = useId();
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  const open = (hovered || focused) && !dismissed;

  // Esc closes it wherever focus is (WCAG 1.4.13: hover content must be dismissible).
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setDismissed(true);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);

  if (!entry) {
    return <span className={className}>{children ?? termId}</span>;
  }

  const readMore = entry.lessonId && onReadMore ? entry.lessonId : undefined;
  const onBlur = (e: FocusEvent<HTMLSpanElement>) => {
    // Focus moving into the popup's buttons keeps it open.
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setFocused(false);
  };

  return (
    <span
      className={cx("relative inline-block", className)}
      data-term={termId}
      onMouseEnter={() => {
        setHovered(true);
        setDismissed(false);
      }}
      onMouseLeave={() => setHovered(false)}
      onFocus={() => {
        if (!focused) setDismissed(false);
        setFocused(true);
      }}
      onBlur={onBlur}
    >
      <span
        tabIndex={0}
        aria-describedby={tipId}
        className="cursor-help underline decoration-muted decoration-dotted decoration-1 underline-offset-2"
      >
        {children ?? entry.term}
      </span>
      <span
        hidden={!open}
        data-term-popup=""
        className="absolute top-full left-0 z-50 mt-1 w-max max-w-[320px] rounded-md border border-line bg-s3 p-3 text-left text-[13px] leading-snug font-normal whitespace-normal text-text"
      >
        <span role="tooltip" id={tipId} className="block">
          {entry.short}
        </span>
        {(readMore || onAskCoach) && (
          <span className="mt-2 flex flex-wrap gap-3">
            {readMore && (
              <button
                type="button"
                className="text-[13px] font-medium text-accent-text hover:underline"
                onClick={() => onReadMore?.(readMore)}
              >
                Read more
              </button>
            )}
            {onAskCoach && (
              <button
                type="button"
                className="text-[13px] font-medium text-accent-text hover:underline"
                onClick={() => {
                  setDismissed(true);
                  onAskCoach(termId, entry.term);
                }}
              >
                Ask the coach about this
              </button>
            )}
          </span>
        )}
      </span>
    </span>
  );
}
