// The right-side dock's frame (docs/UI_SPEC.md §5.8): width, resize handle, header, Esc.
// Shared by the Omni dock (Pro) and the coach dock (Guided, §10.9). Both use the one `open`
// flag in `omniStore` and the one saved width (settings `omniDockWidth`).

import { useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { IconButton } from "../../components";
import { CloseIcon } from "../../components/icons";
import { useSettings, useUpdateSettings } from "../../lib/settings";
import { useOmniStore } from "./omniStore";

export const DOCK_MIN = 380;
export const DOCK_MAX = 640;
export const DOCK_DEFAULT = 460;
const KEY_STEP = 20;

export function clampDockWidth(px: number): number {
  if (!Number.isFinite(px)) return DOCK_DEFAULT;
  return Math.round(Math.min(DOCK_MAX, Math.max(DOCK_MIN, px)));
}

export type DockFrameProps = {
  /** The dock's element id (the top-bar button's `aria-controls`). */
  id: string;
  title: ReactNode;
  closeLabel: string;
  resizeLabel: string;
  children: ReactNode;
};

/** Mount only while the dock is open. */
export function DockFrame({ id, title, closeLabel, resizeLabel, children }: DockFrameProps) {
  const setOpen = useOmniStore((s) => s.setOpen);
  const settings = useSettings();
  const saveSettings = useUpdateSettings();
  const saved = clampDockWidth(settings.data?.omniDockWidth ?? DOCK_DEFAULT);
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const drag = useRef<{ x: number; w: number } | null>(null);
  const width = dragWidth ?? saved;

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
      // An open tooltip in the dock (figures, citations) takes the first Esc.
      if (e.currentTarget.querySelector('[role="tooltip"]:not([hidden])')) return;
      e.preventDefault();
      setOpen(false);
    }
  }

  return (
    <aside
      id={id}
      aria-labelledby={`${id}-title`}
      className="relative flex h-full shrink-0 flex-col border-l border-line bg-bg-side"
      style={{ width }}
      onKeyDown={onDockKey}
      data-testid={id}
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={resizeLabel}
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
        <h2 id={`${id}-title`} className="text-[15px] font-semibold text-text">
          {title}
        </h2>
        <IconButton label={closeLabel} icon={<CloseIcon />} onClick={() => setOpen(false)} />
      </header>
      {children}
    </aside>
  );
}
