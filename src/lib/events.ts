// Typed Tauri event subscriptions (docs/IPC.md § Events).
// Every listen() must be unlistened on unmount; components use useTauriEvent.
import { useEffect, useRef } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AccountBalances, SessionState } from "./types";

export type PollerKind = "quotes" | "portfolio" | "orders" | "omni" | "clock";

export type PollerHealthEvent = {
  poller: PollerKind;
  lastOkAt?: string;
  state: "ok" | "backing_off" | "paused" | "error";
  message?: string;
};

export type MarketStatusEvent = {
  at: string;
  isOpen: boolean;
  session: "overnight" | "pre_market" | "regular" | "after_hours" | null;
  nextChange?: string;
};

export type TauriEventMap = {
  "session-changed": SessionState;
  "live-trading-changed": { on: boolean };
  "poller-health": PollerHealthEvent;
  "rate-limited": { until: string };
  "market-status": MarketStatusEvent;
  "position-update": { at: string; balances: AccountBalances; positions: unknown[] };
  "market-data": { at: string; snapshots: unknown[] };
  "order-update": {
    at: string;
    open: unknown[];
    recentExecutions: unknown[];
    unknown: { clientOrderId: string; state: "checking" | "found" | "not_found" }[];
  };
  "alert-fired": { alertId: string; message: string; at: string };
  "preview-invalidated": { token: string; reason: "expired" | "edited" };
};

export function useTauriEvent<K extends keyof TauriEventMap>(
  event: K,
  handler: (payload: TauriEventMap[K]) => void,
): void {
  const handlerRef = useRef(handler);
  useEffect(() => {
    handlerRef.current = handler;
  }, [handler]);

  useEffect(() => {
    let active = true;
    let unlisten: UnlistenFn | undefined;

    void listen<TauriEventMap[K]>(event, (e) => {
      if (active) {
        handlerRef.current(e.payload);
      }
    }).then((fn) => {
      if (!active) {
        fn();
      } else {
        unlisten = fn;
      }
    });

    return () => {
      active = false;
      if (unlisten) {
        unlisten();
      }
    };
  }, [event]);
}
