// Omni composer (docs/UI_SPEC.md §5.8): textarea (2 rows, grows to 6), 44 px send button,
// Enter sends, Shift+Enter adds a newline, disclaimer footer.

import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { cx } from "../../components/cx";

export const COMPOSER_FOOTER = "AI responses can be wrong. Not investment advice.";

const LINE_PX = 20;
const PAD_PX = 16;

function SendIcon() {
  return (
    <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
      <path
        d="M5 12h13M13 6l6 6-6 6"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export type ComposerProps = {
  onSend: (text: string) => void;
  /** e.g. while Omni is still answering. */
  disabled?: boolean;
  disabledReason?: string;
  textareaRef?: RefObject<HTMLTextAreaElement | null>;
  /** The words, for the coach's composer (UI_SPEC §10.9); Omni's by default. */
  label?: string;
  placeholder?: string;
  sendLabel?: string;
  footer?: ReactNode;
  /** Longest message in characters; a longer one shows `message` and can't be sent. */
  limit?: { max: number; message: string };
};

export function Composer({
  onSend,
  disabled = false,
  disabledReason,
  textareaRef,
  label = "Message Omni",
  placeholder = "Ask Omni…",
  sendLabel = "Send message",
  footer = COMPOSER_FOOTER,
  limit,
}: ComposerProps) {
  const id = useId();
  const [text, setText] = useState("");
  const ownRef = useRef<HTMLTextAreaElement>(null);
  const ref = textareaRef ?? ownRef;
  const tooLong = limit !== undefined && [...text].length > limit.max;
  const canSend = !disabled && !tooLong && text.trim() !== "";

  // Grow from 2 to 6 rows with the content.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    const max = LINE_PX * 6 + PAD_PX;
    const min = LINE_PX * 2 + PAD_PX;
    el.style.height = `${Math.min(max, Math.max(min, el.scrollHeight))}px`;
  }, [text, ref]);

  function send() {
    // Sent exactly as typed (IPC.md `omni_send`); a whitespace-only message isn't sent.
    if (!canSend) return;
    onSend(text);
    setText("");
  }

  function onKeyDown(e: KeyboardEvent<HTMLTextAreaElement>) {
    if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      send();
    }
  }

  return (
    <div className="flex flex-col gap-2 border-t border-line p-3">
      <form
        className="flex items-end gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <label htmlFor={id} className="sr-only">
          {label}
        </label>
        <textarea
          id={id}
          ref={ref}
          rows={2}
          value={text}
          placeholder={placeholder}
          aria-invalid={tooLong || undefined}
          aria-describedby={tooLong ? `${id}-limit` : undefined}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={onKeyDown}
          className={cx(
            "min-w-0 flex-1 resize-none rounded-sm border border-line bg-s1 px-3 py-2 text-[14px] leading-5 text-text",
            "placeholder:text-muted",
          )}
        />
        <button
          type="submit"
          aria-label={sendLabel}
          title={disabled ? disabledReason : undefined}
          disabled={!canSend}
          className="inline-flex h-11 w-11 shrink-0 items-center justify-center rounded-sm bg-accent text-white transition-[filter] duration-150 ease-out hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-40"
        >
          <SendIcon />
        </button>
      </form>
      {tooLong && (
        <p id={`${id}-limit`} role="alert" className="text-[12px] text-loss-text">
          {limit.message}
        </p>
      )}
      <div className="text-[11px] text-muted">{footer}</div>
    </div>
  );
}
