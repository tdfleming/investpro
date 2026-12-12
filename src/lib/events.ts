// Typed Tauri event subscriptions (docs/IPC.md § Events).
// Every listen() must be unlistened on unmount; components use useTauriEvent.
import { useEffect, useRef } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useQueryClient } from "@tanstack/react-query";
import { announce } from "./announce";
import { fmtPrice, fmtQty } from "./format";
import type { UpdateCheck } from "./ipc";
import type {
  PaperFill,
  AccountBalances,
  AlertFiredEvent,
  AppErrorKind,
  CoachResponseEvent,
  MarketDataSnapshot,
  ModeState,
  Money,
  OmniResponseEvent,
  OrderUpdate,
  PaperUpdate,
  PlanHealth,
  Position,
  SessionState,
} from "./types";

export type PollerKind = "quotes" | "portfolio" | "orders" | "omni" | "clock";

export type PollerHealthEvent = {
  poller: PollerKind;
  lastOkAt?: string;
  state: "ok" | "backing_off" | "paused" | "error";
  message?: string;
  /** `AppError.kind` of a failed run (P8-07 banners); absent on ok / paused. */
  errorKind?: AppErrorKind;
};

export type MarketStatusEvent = {
  at: string;
  isOpen: boolean;
  session: "overnight" | "pre_market" | "regular" | "after_hours" | null;
  nextChange?: string;
};

export type PositionUpdateEvent = {
  at: string;
  balances: AccountBalances;
  positions: Position[];
};

export type MarketDataEvent = { at: string; snapshots: MarketDataSnapshot[] };

/** IPC.md `preview-invalidated`: disable Submit, show "Preview expired. Preview again." */
export type PreviewInvalidatedEvent = {
  token: string;
  /** "mode_changed": a Guided/Pro or Practice/Real change (N1-03). */
  reason: "expired" | "edited" | "mode_changed";
};

/** Query key for one instrument's latest snapshot (IPC.md `market-data`). */
export const snapshotKey = (instrumentId: string) => ["snapshot", instrumentId] as const;

/** Query keys for account-scoped portfolio data; the account id keeps accounts apart. */
export const balancesKey = (accountId: number | undefined) => ["balances", accountId] as const;
export const positionsKey = (accountId: number | undefined) => ["positions", accountId] as const;

/** Query keys for account-scoped order data (IPC.md `order-update`, `list_orders`). */
export const openOrdersKey = (accountId: number | undefined) =>
  ["orders", "open", accountId] as const;
export const allOrdersKey = (accountId: number | undefined) =>
  ["orders", "all", accountId] as const;
export const unknownOrdersKey = (accountId: number | undefined) =>
  ["orders", "unknown", accountId] as const;
export const fillsTodayKey = (accountId: number | undefined) =>
  ["executions", "today", accountId] as const;

/** Query key for the rules-based plan health (IPC.md `plan_health`, `plan-health`). */
export const planHealthKey = ["plan", "health"] as const;

/** Query keys for the practice account (IPC.md `paper_*`, `paper-update`). */
export const paperKeys = {
  all: ["paper"] as const,
  account: ["paper", "account"] as const,
  positions: ["paper", "positions"] as const,
  openOrders: ["paper", "orders", "open"] as const,
  allOrders: ["paper", "orders", "all"] as const,
  fills: ["paper", "fills"] as const,
};

export type TauriEventMap = {
  "coach-response": CoachResponseEvent;
  "session-changed": SessionState;
  "live-trading-changed": { on: boolean };
  "poller-health": PollerHealthEvent;
  "rate-limited": { until: string };
  "market-status": MarketStatusEvent;
  "position-update": PositionUpdateEvent;
  "market-data": MarketDataEvent;
  /** Open orders, today's fills and unknown-outcome rows for `accountId`. */
  "order-update": OrderUpdate;
  /** Alerts engine fired a rule (the OS notification is sent from Rust). */
  "alert-fired": AlertFiredEvent;
  "preview-invalidated": PreviewInvalidatedEvent;
  /** Omni poller: the response's parts so far; `final` stops the spinner. */
  "omni-response": OmniResponseEvent;
  /** P8-04: the quiet launch check found a newer version (prod build only). */
  "update-available": UpdateCheck;
  /** N1-03: any Guided/Pro or Practice/Real change (main window only). */
  "mode-changed": ModeState;
  /**
   * N1-04: plan health, only when `status` or `reasons` changed (portfolio poller, real
   * money) and after `plan_accept`. Refetch `plan_health` for fresher figures.
   */
  "plan-health": PlanHealth;
  /**
   * N2-02: the practice account after a paper submit, a fill on a quote poll, a cancel, a
   * DAY expiry or a reset (main window only).
   */
  "paper-update": PaperUpdate;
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

/**
 * Mount once (in the Shell): writes every `position-update` from the portfolio poller into
 * the `['balances', accountId]` and `['positions', accountId]` query cache (IPC.md).
 */
export function usePositionUpdates(): void {
  const queryClient = useQueryClient();
  useTauriEvent("position-update", (payload) => {
    const accountId = payload.balances.account_id;
    queryClient.setQueryData(balancesKey(accountId), payload.balances);
    queryClient.setQueryData(positionsKey(accountId), payload.positions);
  });
}

/**
 * Mount once (in the Shell): writes every snapshot from the quote poller's `market-data`
 * event into the `['snapshot', instrumentId]` query cache (IPC.md). Read it with
 * `useQuotes` (src/lib/useQuotes.ts).
 */
export function useMarketDataUpdates(): void {
  const queryClient = useQueryClient();
  useTauriEvent("market-data", (payload) => {
    // Stamp the cache with the poll time so "ClearStreet · Ns ago" shows its true age.
    const polledAt = new Date(payload.at).getTime();
    const options = Number.isNaN(polledAt) ? undefined : { updatedAt: polledAt };
    for (const snapshot of payload.snapshots) {
      queryClient.setQueryData(snapshotKey(snapshot.instrument_id), snapshot, options);
    }
  });
}

/** How recent a fill in `paper-update` must be (vs the event's `at`) to be announced. */
export const PAPER_FILL_ANNOUNCE_WINDOW_MS = 60_000;

/** "Practice order filled: Bought 4 AAPL at 210.14." (live region, IPC.md `paper-update`). */
export function paperFillAnnouncement(fill: PaperFill): string {
  const verb = fill.side === "BUY" ? "Bought" : "Sold";
  return `Practice order filled: ${verb} ${fmtQty(fill.quantity)} ${fill.symbol} at ${fmtPrice(fill.price)}.`;
}

/**
 * Mount once (N2-03, in the Shell): writes every `paper-update` into the practice account,
 * positions and open-orders caches (`paperKeys`); marks the all-orders and fills lists and
 * plan health stale (the paper engine emits `plan-health` only when the status or reasons
 * change, but the mix figures move with every fill); and announces each fill it hasn't seen
 * that happened within a minute of the event (the payload carries the latest 20 fills).
 * Fills are announced only while `currentMoney()` is `practice`: with real money a resting
 * practice order can still fill, but "Practice order filled" would be confusing next to
 * real orders. The caches are refreshed either way, and such fills count as seen (they are
 * not announced later after a switch to practice). `currentMoney` reads the mode store.
 */
export function usePaperUpdates(currentMoney: () => Money | undefined): void {
  const queryClient = useQueryClient();
  const seen = useRef(new Set<string>());
  useTauriEvent("paper-update", (payload) => {
    queryClient.setQueryData(paperKeys.account, payload.account);
    queryClient.setQueryData(paperKeys.positions, payload.positions);
    queryClient.setQueryData(paperKeys.openOrders, payload.openOrders);
    void queryClient.invalidateQueries({ queryKey: paperKeys.allOrders });
    void queryClient.invalidateQueries({ queryKey: paperKeys.fills });
    void queryClient.invalidateQueries({ queryKey: planHealthKey });
    // The graduation checklist counts practice trades (`learnKeys.graduation`).
    void queryClient.invalidateQueries({ queryKey: ["learn", "graduation"] });
    const at = new Date(payload.at).getTime();
    const practice = currentMoney() === "practice";
    // Oldest first, so several fills are read in the order they happened.
    for (const fill of [...payload.recentFills].reverse()) {
      if (seen.current.has(fill.id)) continue;
      seen.current.add(fill.id);
      if (!practice) continue;
      const filledAt = new Date(fill.at).getTime();
      if (Number.isNaN(at) || Number.isNaN(filledAt)) continue;
      if (at - filledAt <= PAPER_FILL_ANNOUNCE_WINDOW_MS) announce(paperFillAnnouncement(fill));
    }
  });
}

/**
 * Mount once (in the Shell): writes every `plan-health` into the `['plan', 'health']` query
 * cache (IPC.md). A `mode-changed` (Practice/Real or Guided/Pro) changes which money the
 * health is for, so it marks the cached value stale and refetches it. A payload for another
 * money than `currentMoney()` (computed before a switch, delivered after it) is dropped.
 * `currentMoney` reads the mode store (passed in, so this module doesn't import it).
 */
export function usePlanHealthUpdates(currentMoney: () => Money | undefined): void {
  const queryClient = useQueryClient();
  useTauriEvent("plan-health", (payload) => {
    if (payload.money !== currentMoney()) return;
    queryClient.setQueryData(planHealthKey, payload);
  });
  useTauriEvent("mode-changed", () => {
    void queryClient.invalidateQueries({ queryKey: planHealthKey });
  });
}
