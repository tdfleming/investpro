// Omni dock (docs/UI_SPEC.md §5.8): right-side dock toggled from the top bar (⌘J / Ctrl+J),
// pushes the content area, 460 px by default, resizable 380–640 px (saved as settings
// `omniDockWidth`). Entitlement gates the chat; the consent screen replaces the body.

import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { Button, ErrorState, IconButton, Select, Skeleton } from "../../components";
import { CloseIcon } from "../../components/icons";
import { useTauriEvent, type PollerHealthEvent } from "../../lib/events";
import { useSettings, useUpdateSettings } from "../../lib/settings";
import { toAppError } from "../../lib/types";
import { Composer } from "./Composer";
import { ConsentScreen, NotEntitled } from "./Consent";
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

export const DOCK_MIN = 380;
export const DOCK_MAX = 640;
export const DOCK_DEFAULT = 460;
const KEY_STEP = 20;
const NEW_THREAD = "__new__";

export function clampDockWidth(px: number): number {
  if (!Number.isFinite(px)) return DOCK_DEFAULT;
  return Math.round(Math.min(DOCK_MAX, Math.max(DOCK_MIN, px)));
}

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

export function OmniDock() {
  const open = useOmniStore((s) => s.open);
  const setOpen = useOmniStore((s) => s.setOpen);
  const settings = useSettings();
  const saveSettings = useUpdateSettings();
  const saved = clampDockWidth(settings.data?.omniDockWidth ?? DOCK_DEFAULT);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const drag = useRef<{ x: number; w: number } | null>(null);
  const width = dragWidth ?? saved;

  if (!open) return null;

  function persist(px: number) {
    const w = clampDockWidth(px);
    if (w !== saved) saveSettings.mutate({ omniDockWidth: w });
  }

  function onPointerDown(e: PointerEvent<HTMLDivElement>) {
    drag.current = { x: e.clientX, w: width };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  }
  function onPointerMove(e: PointerEvent<HTMLDivElement>) {
    if (!drag.current) return;
    // The dock is on the right: dragging left widens it.
    setDragWidth(clampDockWidth(drag.current.w + (drag.current.x - e.clientX)));
  }
  function onPointerUp() {
    if (!drag.current) return;
    drag.current = null;
    if (dragWidth !== null) persist(dragWidth);
    setDragWidth(null);
  }
  function onHandleKey(e: KeyboardEvent<HTMLDivElement>) {
    let next: number | null = null;
    if (e.key === "ArrowLeft") next = width + KEY_STEP;
    else if (e.key === "ArrowRight") next = width - KEY_STEP;
    else if (e.key === "Home") next = DOCK_MIN;
    else if (e.key === "End") next = DOCK_MAX;
    if (next === null) return;
    e.preventDefault();
    persist(next);
  }
  function onDockKey(e: KeyboardEvent<HTMLElement>) {
    if (e.key === "Escape" && !e.defaultPrevented) {
      e.preventDefault();
      setOpen(false);
    }
  }

  return (
    <aside
      id="omni-dock"
      aria-labelledby="omni-dock-title"
      className="relative flex h-full shrink-0 flex-col border-l border-line bg-bg-side"
      style={{ width }}
      onKeyDown={onDockKey}
      data-testid="omni-dock"
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize Omni panel"
        aria-valuemin={DOCK_MIN}
        aria-valuemax={DOCK_MAX}
        aria-valuenow={width}
        tabIndex={0}
        className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize hover:bg-line"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={onHandleKey}
      />
      <header className="flex h-12 shrink-0 items-center justify-between gap-2 border-b border-line px-3">
        <h2 id="omni-dock-title" className="text-[15px] font-semibold text-text">
          Omni
        </h2>
        <IconButton label="Close Omni" icon={<CloseIcon />} onClick={() => setOpen(false)} />
      </header>
      <OmniHealth />
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        <Body />
      </div>
    </aside>
  );
}
