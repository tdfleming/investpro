// Omni dock (docs/UI_SPEC.md §5.8): right-side dock toggled from the top bar (⌘J / Ctrl+J),
// pushes the content area, 460 px by default, resizable 380–640 px (saved as settings
// `omniDockWidth`). Entitlement gates the chat; the consent screen replaces the body.

import { useEffect, useRef, useState } from "react";
import { Button, ErrorState, Select, Skeleton } from "../../components";
import { useTauriEvent, type PollerHealthEvent } from "../../lib/events";
import { toAppError } from "../../lib/types";
import { Composer } from "./Composer";
import { ConsentScreen, NotEntitled } from "./Consent";
import { DockFrame } from "./DockFrame";
import { MessageList } from "./MessageList";
import { useOmniStore } from "./omniStore";
import {
  useOmniEntitlement,
  useOmniMessages,
  useOmniThreads,
  useOmniTurns,
  useSendOmniMessage,
} from "./queries";
import { isPolling } from "./turns";

const NEW_THREAD = "__new__";

function Chat() {
  const threadId = useOmniStore((s) => s.threadId);
  const selectThread = useOmniStore((s) => s.selectThread);
  const threads = useOmniThreads(true);
  const history = useOmniMessages(threadId);
  const turns = useOmniTurns();
  const send = useSendOmniMessage();
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const threadTurns = (turns.data ?? []).filter((t) => t.threadId === threadId);
  const busy = threadTurns.some(isPolling);

  useEffect(() => {
    textareaRef.current?.focus();
  }, [threadId]);

  const options = [
    ...(threadId === null ? [{ value: NEW_THREAD, label: "New thread" }] : []),
    ...(threads.data ?? []).map((t) => ({ value: t.id, label: t.title || "Untitled thread" })),
  ];
  // A thread just created may not be in the list until it refetches.
  if (threadId !== null && !options.some((o) => o.value === threadId)) {
    options.unshift({ value: threadId, label: "Current thread" });
  }

  return (
    <>
      <div className="flex items-center gap-2 border-b border-line px-3 py-2">
        <label htmlFor="omni-thread" className="sr-only">
          Thread
        </label>
        <Select
          id="omni-thread"
          className="h-8 min-w-0 flex-1 text-[13px]"
          options={options}
          value={threadId ?? NEW_THREAD}
          onChange={(e) => selectThread(e.target.value === NEW_THREAD ? null : e.target.value)}
        />
        <Button size="sm" variant="secondary" onClick={() => selectThread(null)}>
          New thread
        </Button>
      </div>
      {threads.isError && (
        <p role="alert" className="px-4 pt-2 text-[12px] text-loss-text">
          {toAppError(threads.error).message}
        </p>
      )}
      <MessageList history={threadId === null ? null : history} turns={threadTurns} />
      <Composer
        textareaRef={textareaRef}
        disabled={busy}
        disabledReason="Omni is still answering"
        onSend={(text) => void send(text, threadId)}
      />
    </>
  );
}

function OmniHealth() {
  const [health, setHealth] = useState<PollerHealthEvent | null>(null);
  useTauriEvent("poller-health", (p) => {
    if (p.poller === "omni") setHealth(p);
  });
  if (!health || health.state === "ok") return null;
  return (
    <p role="status" className="border-b border-line px-4 py-2 text-[12px] text-live">
      {health.message ?? "Omni is having trouble. Retrying…"}
    </p>
  );
}

function Body() {
  const view = useOmniStore((s) => s.view);
  const entitlement = useOmniEntitlement();
  if (view === "consent") return <ConsentScreen />;
  if (entitlement.isPending) {
    return (
      <div className="flex flex-col gap-2 p-4">
        <Skeleton w="80%" h={20} />
        <Skeleton w="50%" h={20} />
      </div>
    );
  }
  if (entitlement.isError) {
    return (
      <div className="p-4">
        <ErrorState
          error={toAppError(entitlement.error)}
          onRetry={() => void entitlement.refetch()}
        />
      </div>
    );
  }
  if (!entitlement.data.enabled) return <NotEntitled />;
  return <Chat />;
}

/** Everything under the dock's header. Also the coach dock's "Ask ClearStreet Omni" tab. */
export function OmniPanel() {
  return (
    <>
      <OmniHealth />
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <Body />
      </div>
    </>
  );
}

export function OmniDock() {
  const open = useOmniStore((s) => s.open);
  if (!open) return null;
  return (
    <DockFrame id="omni-dock" title="Omni" closeLabel="Close Omni" resizeLabel="Resize Omni panel">
      <OmniPanel />
    </DockFrame>
  );
}
