// Omni message list (docs/UI_SPEC.md §5.8): user bubbles right, assistant text left (plain),
// thinking as a checklist, action cards, and a three-dot indicator with the latest thinking
// line while Rust is polling the response.

import { useEffect, useRef } from "react";
import { Button, ErrorState, Skeleton } from "../../components";
import { omniCancel } from "../../lib/ipc";
import { toAppError, type OmniMessage, type ResponseContentPart } from "../../lib/types";
import { ActionCard } from "./ActionCard";
import { OMNI_INTERRUPTED, isPolling, type OmniTurn } from "./turns";

export const EMPTY_THREAD = "Ask about your portfolio, a symbol, or an order.";

function CheckIcon() {
  return (
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" className="shrink-0">
      <path
        d="M3.5 8.5l3 3 6-7"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function UserBubble({ text }: { text: string }) {
  return (
    <div className="flex justify-end">
      <p
        className="max-w-[85%] rounded-[12px_12px_4px_12px] bg-omni-bubble px-3 py-2 text-[14px] whitespace-pre-wrap text-text"
        data-testid="omni-user-message"
      >
        {text}
      </p>
    </div>
  );
}

function Thinking({ thoughts, done }: { thoughts: string[]; done: boolean }) {
  return (
    <ul className="flex flex-col gap-1" aria-label="Omni's steps">
      {thoughts.map((t, i) => {
        const finished = done || i < thoughts.length - 1;
        return (
          <li key={i} className="flex items-start gap-2 text-[12px] text-muted">
            {finished ? (
              <span className="mt-0.5 text-gain">
                <CheckIcon />
              </span>
            ) : (
              <span
                className="mt-0.5 inline-block h-3.5 w-3.5 shrink-0 rounded-pill border border-line"
                aria-hidden="true"
              />
            )}
            <span>
              {t}
              {finished && <span className="sr-only"> (done)</span>}
            </span>
          </li>
        );
      })}
    </ul>
  );
}

/** Renders a response's parts in order. Unknown part types are skipped. */
function Parts({
  parts,
  responseId,
  done,
}: {
  parts: ResponseContentPart[];
  responseId: string | null;
  done: boolean;
}) {
  return (
    <>
      {parts.map((p, i) => {
        switch (p.type) {
          case "text":
            return (
              <p
                key={i}
                className="text-[14px] whitespace-pre-wrap text-text"
                data-testid="omni-assistant-text"
              >
                {p.text}
              </p>
            );
          case "thinking":
            return <Thinking key={i} thoughts={p.thoughts} done={done} />;
          case "structured_action":
            return <ActionCard key={p.action_id} part={p} responseId={responseId} />;
          default:
            return null;
        }
      })}
    </>
  );
}

function latestThought(parts: ResponseContentPart[]): string | null {
  for (let i = parts.length - 1; i >= 0; i -= 1) {
    const p = parts[i];
    if (p.type === "thinking" && p.thoughts.length > 0) return p.thoughts[p.thoughts.length - 1];
  }
  return null;
}

function TypingIndicator({
  thought,
  responseId,
}: {
  thought: string | null;
  responseId: string | null;
}) {
  return (
    <div className="flex items-center gap-3" role="status" aria-live="polite">
      <span className="flex items-center gap-1" aria-hidden="true">
        {[0, 1, 2].map((i) => (
          <span
            key={i}
            className="h-1.5 w-1.5 animate-pulse rounded-pill bg-muted motion-reduce:animate-none"
            style={{ animationDelay: `${i * 150}ms` }}
          />
        ))}
      </span>
      <span className="min-w-0 flex-1 truncate text-[12px] text-muted">
        {thought ?? "Omni is thinking…"}
      </span>
      {responseId && (
        <Button
          variant="ghost"
          size="sm"
          onClick={() => void omniCancel(responseId).catch(() => undefined)}
        >
          Stop
        </Button>
      )}
    </div>
  );
}

function Notice({ children }: { children: string }) {
  return (
    <p role="alert" className="text-[13px] text-loss-text">
      {children}
    </p>
  );
}

function HistoryMessage({ m }: { m: OmniMessage }) {
  if (m.role === "USER") {
    const text = m.content.parts
      .map((p) => (p.type === "text" ? p.text : ""))
      .filter((t) => t !== "")
      .join("\n");
    return text ? <UserBubble text={text} /> : null;
  }
  const interrupted =
    m.outcome === "errored" && (!m.error || m.error.code === "execution_interrupted");
  return (
    <div className="flex flex-col gap-2">
      {/* History parts weren't polled this session: Rust can't convert their orders. */}
      <Parts parts={m.content.parts} responseId={null} done />
      {interrupted && <Notice>{OMNI_INTERRUPTED}</Notice>}
      {m.outcome === "errored" && !interrupted && m.error && <Notice>{m.error.message}</Notice>}
    </div>
  );
}

function LiveTurn({ turn }: { turn: OmniTurn }) {
  const polling = isPolling(turn);
  return (
    <div className="flex flex-col gap-2" data-testid="omni-turn">
      {turn.userText && <UserBubble text={turn.userText} />}
      <div className="flex flex-col gap-2">
        <Parts parts={turn.parts} responseId={turn.responseId} done={!polling} />
        {polling && (
          <TypingIndicator thought={latestThought(turn.parts)} responseId={turn.responseId} />
        )}
        {turn.sendError && <Notice>{turn.sendError.message}</Notice>}
        {turn.final && turn.interrupted && <Notice>{OMNI_INTERRUPTED}</Notice>}
        {turn.final && turn.errorMessage && <Notice>{turn.errorMessage}</Notice>}
        {turn.final && turn.status === "canceled" && (
          <p className="text-[12px] text-muted">Stopped.</p>
        )}
      </div>
    </div>
  );
}

export type MessageListProps = {
  /** History from `omni_get_messages` (undefined for a new thread). */
  history: {
    data?: OmniMessage[];
    isPending: boolean;
    isError: boolean;
    error: unknown;
    refetch: () => unknown;
  } | null;
  turns: OmniTurn[];
};

export function MessageList({ history, turns }: MessageListProps) {
  const endRef = useRef<HTMLDivElement>(null);
  const lastTurn = turns[turns.length - 1];
  const scrollKey = `${history?.data?.length ?? 0}:${turns.length}:${lastTurn?.parts.length ?? 0}:${lastTurn?.final ?? ""}`;

  useEffect(() => {
    endRef.current?.scrollIntoView?.({ block: "end" });
  }, [scrollKey]);

  const messages = [...(history?.data ?? [])].sort((a, b) => a.seq - b.seq);
  const empty = messages.length === 0 && turns.length === 0;

  return (
    <div
      className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-4"
      role="log"
      aria-label="Omni conversation"
      data-testid="omni-messages"
    >
      {history?.isPending ? (
        <div className="flex flex-col gap-2">
          <Skeleton w="60%" h={36} className="self-end" />
          <Skeleton w="90%" h={48} />
        </div>
      ) : history?.isError ? (
        <ErrorState error={toAppError(history.error)} onRetry={() => void history.refetch()} />
      ) : (
        empty && <p className="text-[13px] text-muted">{EMPTY_THREAD}</p>
      )}
      {messages.map((m) => (
        <HistoryMessage key={m.id} m={m} />
      ))}
      {turns.map((t) => (
        <LiveTurn key={t.turnId} turn={t} />
      ))}
      <div ref={endRef} />
    </div>
  );
}
