// Omni answer feedback (docs/UI_SPEC.md §5.8, task P8-05): thumbs up / down on a completed
// assistant message, an optional comment, one submission per message (`omni_feedback`).

import { useId, useState } from "react";
import { create } from "zustand";
import { Button } from "../../components";
import { cx } from "../../components/cx";
import { SvgIcon, type IconProps } from "../../components/icons";
import { omniFeedback } from "../../lib/ipc";
import { toAppError, type AppError } from "../../lib/types";

export type FeedbackRating = "up" | "down";

export const FEEDBACK_COPY = {
  prompt: "Was this helpful?",
  up: "Helpful",
  down: "Not helpful",
  comment: "Comment (optional)",
  send: "Send feedback",
  sending: "Sending…",
  cancel: "Cancel",
  thanks: "Thanks for the feedback",
} as const;

/** Rust's limit (`omni::feedback`). */
export const FEEDBACK_MAX_CHARS = 2000;

type FeedbackStore = {
  /** Message ids already rated this run. Not cleared on account switch: ids are unique. */
  sent: Record<string, FeedbackRating>;
  markSent: (messageId: string, rating: FeedbackRating) => void;
};

export const useFeedbackStore = create<FeedbackStore>((set) => ({
  sent: {},
  markSent: (messageId, rating) => set((s) => ({ sent: { ...s.sent, [messageId]: rating } })),
}));

function ThumbIcon({ down, ...props }: IconProps & { down?: boolean }) {
  return (
    <SvgIcon {...props}>
      <g transform={down ? "rotate(180 12 12)" : undefined}>
        <path d="M7 10v10H4V10h3Z" />
        <path d="M7 10l4-7c1.4 0 2.3 1 2 2.4L12.5 9H19a2 2 0 0 1 2 2.3l-1.2 7A2 2 0 0 1 17.8 20H7" />
      </g>
    </SvgIcon>
  );
}

function ThumbButton({
  rating,
  pressed,
  disabled,
  onClick,
}: {
  rating: FeedbackRating;
  pressed: boolean;
  disabled: boolean;
  onClick: () => void;
}) {
  const label = rating === "up" ? FEEDBACK_COPY.up : FEEDBACK_COPY.down;
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={pressed}
      disabled={disabled}
      onClick={onClick}
      className={cx(
        "inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-sm border",
        "transition-colors duration-150 ease-out disabled:cursor-not-allowed",
        pressed
          ? "border-accent-text bg-s3 text-text"
          : "border-line bg-s2 text-text-2 hover:bg-s3 hover:text-text disabled:opacity-40",
      )}
    >
      <ThumbIcon down={rating === "down"} />
    </button>
  );
}

/** Feedback row for one completed assistant message (`messageId` = spec Message id). */
export function Feedback({ messageId }: { messageId: string }) {
  return <FeedbackRow messageId={messageId} send={omniFeedback} testId="omni-feedback" />;
}

/** The row itself, shared with the coach's answers (UI_SPEC §10.9). */
export function FeedbackRow({
  messageId,
  send,
  testId,
  hint,
}: {
  messageId: string;
  send: (id: string, rating: FeedbackRating, comment?: string) => Promise<unknown>;
  testId: string;
  /** Shown under the comment box, e.g. where the feedback goes. */
  hint?: string;
}) {
  const sent = useFeedbackStore((s) => s.sent[messageId]);
  const markSent = useFeedbackStore((s) => s.markSent);
  const commentId = useId();
  const [rating, setRating] = useState<FeedbackRating | null>(null);
  const [comment, setComment] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<AppError | null>(null);

  async function submit() {
    if (!rating || busy || sent) return;
    setBusy(true);
    setError(null);
    try {
      // A blank comment is left out (Rust drops it too).
      await send(messageId, rating, comment.trim() === "" ? undefined : comment);
      markSent(messageId, rating);
    } catch (e) {
      setError(toAppError(e));
    } finally {
      setBusy(false);
    }
  }

  const shown = sent ?? rating;
  const locked = sent !== undefined || busy;

  return (
    <div className="flex flex-col gap-2" data-testid={testId}>
      <div className="flex items-center gap-2">
        <span className="text-[12px] text-muted">{FEEDBACK_COPY.prompt}</span>
        {(["up", "down"] as const).map((r) => (
          <ThumbButton
            key={r}
            rating={r}
            pressed={shown === r}
            disabled={locked}
            onClick={() => {
              setRating(r);
              setError(null);
            }}
          />
        ))}
        {sent !== undefined && (
          <span role="status" className="text-[12px] text-muted">
            {FEEDBACK_COPY.thanks}
          </span>
        )}
      </div>
      {sent === undefined && rating !== null && (
        <form
          className="flex flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <label htmlFor={commentId} className="text-[12px] font-semibold text-muted">
            {FEEDBACK_COPY.comment}
          </label>
          <textarea
            id={commentId}
            rows={2}
            maxLength={FEEDBACK_MAX_CHARS}
            value={comment}
            disabled={busy}
            onChange={(e) => setComment(e.target.value)}
            className="resize-none rounded-sm border border-line bg-s1 px-3 py-2 text-[13px] leading-5 text-text"
          />
          {hint && <p className="text-[12px] text-muted">{hint}</p>}
          <div className="flex items-center gap-2">
            <Button type="submit" variant="secondary" size="sm" disabled={busy}>
              {busy ? FEEDBACK_COPY.sending : FEEDBACK_COPY.send}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={busy}
              onClick={() => {
                setRating(null);
                setComment("");
                setError(null);
              }}
            >
              {FEEDBACK_COPY.cancel}
            </Button>
          </div>
          {error && (
            <p role="alert" className="text-[12px] text-loss-text">
              {error.message}
              {error.requestId && <span className="font-num"> Request ID: {error.requestId}</span>}
            </p>
          )}
        </form>
      )}
    </div>
  );
}
