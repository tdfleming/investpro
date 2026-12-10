// First-run safety tour (UI_SPEC §6.4, task P7-03).
//
// A short, skippable in-window dialog that explains the safety model: live trading off by
// default, preview before submit, the native confirm dialog, and Cancel all. It is purely
// informational: it calls no trading command, changes no trading state and enables
// nothing. The only write is `update_settings({ safetyTourSeen: true })` when the tour is
// finished or skipped.
//
// Opens by itself once the session is `connected` and `safetyTourSeen` is false (first
// connect or unlock); Settings → Safety → "Show safety tour" opens it again.
import { useEffect, useId, useRef, useState } from "react";
import { Button } from "../../components";
import { useSettings, useUpdateSettings } from "../../lib/settings";
import { useSessionStore } from "../shell/sessionStore";
import { useFirstRunHoldsTour } from "../welcome/firstRun";
import {
  BACK_LABEL,
  DONE_LABEL,
  NEXT_LABEL,
  REOPEN_NOTE,
  SKIP_LABEL,
  stepLabel,
  TOUR_LABEL,
  TOUR_STEPS,
  type TourVisual,
} from "./safetyTourCopy";
import { useSafetyTourStore } from "./safetyTourStore";

const FOCUSABLE = 'button:not([disabled]), [href], [tabindex]:not([tabindex="-1"])';
/** ⌘/Ctrl + K (search), J (Omni), 1…8 (side nav): UI_SPEC §8. */
const APP_SHORTCUT = /^[jk1-8]$/i;

/** A static picture of a top-bar control. Not a button: it does nothing and is hidden from AT. */
function Visual({ kind }: { kind: TourVisual }) {
  if (kind === "live-off") {
    return (
      <div aria-hidden="true" className="flex items-center gap-2 text-[12px] text-muted">
        <span>Top bar:</span>
        <span className="flex h-8 items-center gap-1.5 rounded-sm border border-line bg-s2 px-2.5 text-[12px] font-semibold tracking-[0.04em] text-text-2 uppercase">
          <span className="inline-block h-2 w-2 rounded-pill border border-text-2" />
          LIVE TRADING OFF
        </span>
      </div>
    );
  }
  if (kind === "cancel-all") {
    return (
      <div aria-hidden="true" className="flex items-center gap-2 text-[12px] text-muted">
        <span>Top bar:</span>
        <span className="flex h-8 items-center rounded-sm bg-danger px-3 text-[13px] font-medium text-white">
          Cancel all (n)
        </span>
      </div>
    );
  }
  return null;
}

export type SafetyTourDialogProps = {
  /** Called once when the tour is finished (Done) or skipped (Skip tour, Esc). */
  onClose: () => void;
};

export function SafetyTourDialog({ onClose }: SafetyTourDialogProps) {
  const uid = useId();
  const titleId = `${uid}-title`;
  const bodyId = `${uid}-body`;
  const panel = useRef<HTMLDivElement>(null);
  const nextRef = useRef<HTMLButtonElement>(null);
  const [index, setIndex] = useState(0);
  const step = TOUR_STEPS[index] ?? TOUR_STEPS[0];
  const last = index === TOUR_STEPS.length - 1;

  // Focus the primary button on open; give focus back to the opener on close.
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    nextRef.current?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, []);

  // Keyboard handling lives on the window (capture phase) so it works even when a mouse
  // click on the backdrop has moved focus to <body>.
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);
  useEffect(() => {
    function onKey(e: globalThis.KeyboardEvent) {
      const root = panel.current;
      if (!root) return;
      if (e.key === "Escape") {
        // Esc skips the tour; don't let it also close a popover or the Omni dock behind it.
        e.preventDefault();
        e.stopPropagation();
        onCloseRef.current();
        return;
      }
      if ((e.metaKey || e.ctrlKey) && APP_SHORTCUT.test(e.key)) {
        // App shortcuts (search, Omni, side nav) would act behind the modal.
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      if (e.key !== "Tab") return;
      // Keep keyboard focus inside the dialog.
      const items = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE));
      const first = items[0];
      const lastItem = items[items.length - 1];
      if (!first || !lastItem) return;
      const active = document.activeElement;
      const outside = !root.contains(active);
      if (e.shiftKey && (outside || active === first)) {
        e.preventDefault();
        lastItem.focus();
      } else if (!e.shiftKey && (outside || active === lastItem)) {
        e.preventDefault();
        first.focus();
      }
    }
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);

  function onBack() {
    const prev = Math.max(0, index - 1);
    setIndex(prev);
    // "Back" disappears on the first step: keep focus on a visible button.
    if (prev === 0) nextRef.current?.focus();
  }

  function onNext() {
    if (last) onClose();
    else setIndex(index + 1);
  }

  if (!step) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-bg/80 p-4">
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={bodyId}
        className="flex w-full max-w-[520px] flex-col gap-4 rounded-lg border border-line bg-s1 p-6"
      >
        <div aria-live="polite" className="flex flex-col gap-3">
          <p className="text-[12px] font-semibold text-muted">
            {TOUR_LABEL} · {stepLabel(index)}
          </p>
          <h2 id={titleId} className="text-[17px] font-semibold text-text">
            {step.title}
          </h2>
          <Visual kind={step.visual} />
          <div id={bodyId} className="flex flex-col gap-2.5 text-[14px] leading-[1.5] text-text-2">
            {step.paragraphs.map((p) => (
              <p key={p}>{p}</p>
            ))}
            {last && <p className="text-[13px] text-muted">{REOPEN_NOTE}</p>}
          </div>
        </div>

        {/* Progress dots: decorative, the "Step n of 4" text carries the meaning. */}
        <div aria-hidden="true" className="flex gap-1.5">
          {TOUR_STEPS.map((s, i) => (
            <span
              key={s.title}
              className={`h-1.5 w-1.5 rounded-pill ${i === index ? "bg-accent-text" : "bg-s3"}`}
            />
          ))}
        </div>

        <div className="flex items-center justify-between gap-2">
          <Button variant="ghost" onClick={onClose}>
            {SKIP_LABEL}
          </Button>
          <div className="flex gap-2">
            {index > 0 && <Button onClick={onBack}>{BACK_LABEL}</Button>}
            <Button ref={nextRef} variant="primary" size="lg" onClick={onNext}>
              {last ? DONE_LABEL : NEXT_LABEL}
            </Button>
          </div>
        </div>
      </div>
    </div>
  );
}

/**
 * Mounted once in the Shell. Opens the tour by itself the first time the session is
 * `connected` and `safetyTourSeen` is false (strictly: an unloaded or failed settings read
 * never opens it), and renders it whenever Settings asks for it.
 */
export function SafetyTourHost() {
  const connected = useSessionStore((s) => s.session?.state === "connected");
  const settings = useSettings(connected);
  const update = useUpdateSettings();
  const open = useSafetyTourStore((s) => s.open);
  const closedThisRun = useSafetyTourStore((s) => s.closedThisRun);
  const show = useSafetyTourStore((s) => s.show);
  const close = useSafetyTourStore((s) => s.close);
  const unseen = settings.data?.safetyTourSeen === false;
  // Guided first run: the tour follows the welcome flow (UI_SPEC §10.2).
  const heldByFirstRun = useFirstRunHoldsTour();

  useEffect(() => {
    if (connected && unseen && !closedThisRun && !open && !heldByFirstRun) show();
  }, [connected, unseen, closedThisRun, open, show, heldByFirstRun]);

  if (!open) return null;

  function onClose() {
    close();
    // Only the first close needs a write; re-opening from Settings changes nothing. A
    // failed save just means the tour opens again at the next launch.
    if (unseen) update.mutate({ safetyTourSeen: true });
  }

  return <SafetyTourDialog onClose={onClose} />;
}
