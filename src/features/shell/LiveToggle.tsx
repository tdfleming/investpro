import { useEffect, useRef, useState } from "react";
import { useTauriEvent } from "../../lib/events";
import { getLiveTrading, setLiveTrading } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { useSessionStore } from "./sessionStore";

/**
 * Top-bar live trading toggle (UI_SPEC §6.1, SAFETY.md §7).
 *
 * Off→On calls `set_live_trading(true)`; Rust raises the native dialog. On→Off calls
 * `set_live_trading(false)`, no dialog. The displayed value comes only from Rust
 * (`get_live_trading` on mount, then every `live-trading-changed` event), never from the
 * click, so pressing "Keep off" or dismissing the dialog leaves it showing off.
 */
export function LiveToggle() {
  const [on, setOn] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // An event that arrives before the initial read wins over the (older) read.
  const heardEvent = useRef(false);
  const connected = useSessionStore((s) => s.session?.state === "connected");

  useEffect(() => {
    let active = true;
    getLiveTrading()
      .then((value) => {
        if (active && !heardEvent.current) setOn(value);
      })
      .catch(() => {
        if (active && !heardEvent.current) setOn(false);
      });
    return () => {
      active = false;
    };
  }, []);

  useTauriEvent("live-trading-changed", (payload) => {
    heardEvent.current = true;
    setOn(payload.on);
  });

  // Turning on needs a connected account; turning off is always possible.
  const disabled = pending || (!on && !connected);

  const onClick = async () => {
    if (disabled) return;
    setPending(true);
    setError(null);
    try {
      await setLiveTrading(!on);
    } catch (e) {
      const err = toAppError(e);
      // The safe button / dismiss: nothing to report, it simply stays off.
      if (err.kind !== "cancelled_by_user") setError(err.message);
    } finally {
      setPending(false);
    }
  };

  const base =
    "flex h-8 items-center gap-1.5 rounded-sm border px-2.5 text-[12px] tracking-[0.04em] uppercase transition-colors duration-150 ease-out disabled:cursor-not-allowed disabled:opacity-60";
  const look = on
    ? "border-live bg-live-soft font-bold text-live"
    : "border-line bg-s2 font-semibold text-text-2";
  const dot = on ? "bg-live" : "border border-text-2";

  return (
    <>
      <button
        type="button"
        aria-pressed={on}
        disabled={disabled}
        title={error ?? undefined}
        onClick={() => void onClick()}
        className={`${base} ${look}`}
      >
        <span aria-hidden="true" className={`inline-block h-2 w-2 rounded-pill ${dot}`} />
        <span>{on ? "LIVE TRADING ON" : "LIVE TRADING OFF"}</span>
      </button>
      <span role="status" className="sr-only">
        {error ?? ""}
      </span>
    </>
  );
}
