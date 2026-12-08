// Status bar poller health (UI_SPEC §4 "Status bar", IPC.md `poller-health`).
import type { PollerHealthEvent, PollerKind } from "../../lib/events";

/**
 * Poll intervals in ms, mirroring the Rust pollers (PLAN.md §11). Used only to decide
 * when a poller's "last updated" is stale (older than 3× its interval).
 * Keep in step with `src-tauri/src/pollers/*.rs`.
 */
export const POLLER_INTERVALS_MS: Record<PollerKind, { open: number; closed: number }> = {
  quotes: { open: 3_000, closed: 60_000 }, // pollers/quotes.rs QUOTE_INTERVALS
  portfolio: { open: 10_000, closed: 300_000 }, // pollers/portfolio.rs
  // pollers/orders.rs: 2 s while orders are open, else 30 s; staleness uses the slower pace.
  orders: { open: 30_000, closed: 30_000 },
  omni: { open: 1_000, closed: 1_000 },
  clock: { open: 60_000, closed: 60_000 }, // pollers/clock.rs
};

/** The pollers shown in the status bar, in order. */
export const STATUS_BAR_POLLERS = [
  { kind: "quotes", label: "Quotes" },
  { kind: "portfolio", label: "Portfolio" },
  { kind: "orders", label: "Orders" },
] as const satisfies readonly { kind: PollerKind; label: string }[];

export type PollerHealthMap = Partial<Record<PollerKind, PollerHealthEvent>>;

/**
 * Merge a new health event. A failed run carries no `lastOkAt`, so keep the previous
 * one: the status bar should still show how old the data on screen is.
 */
export function mergeHealth(prev: PollerHealthMap, event: PollerHealthEvent): PollerHealthMap {
  const lastOkAt = event.lastOkAt ?? prev[event.poller]?.lastOkAt;
  return { ...prev, [event.poller]: { ...event, ...(lastOkAt ? { lastOkAt } : {}) } };
}

/**
 * Interval for staleness. Until the market state is known, use the slower (closed)
 * pace so nothing is flagged stale by mistake.
 */
export function intervalFor(kind: PollerKind, marketOpen: boolean | null): number {
  const iv = POLLER_INTERVALS_MS[kind];
  return marketOpen === true ? iv.open : iv.closed;
}

/** Any poller retrying or failing → the connection dot turns amber ("degraded"). */
export function isDegraded(health: PollerHealthMap): boolean {
  return Object.values(health).some((h) => h.state === "backing_off" || h.state === "error");
}
