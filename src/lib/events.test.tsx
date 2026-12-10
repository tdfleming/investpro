import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  balancesKey,
  paperKeys,
  positionsKey,
  usePaperUpdates,
  usePositionUpdates,
  useTauriEvent,
} from "./events";
import { createQueryClient } from "./queryClient";
import type {
  AccountBalances,
  PaperAccount,
  PaperOrder,
  PaperPosition,
  PaperUpdate,
  Position,
} from "./types";

type Listener = (event: { payload: unknown }) => void;

const listeners = new Map<string, Listener>();
const unlistenSpies: ReturnType<typeof vi.fn>[] = [];

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    const unlisten = vi.fn(() => {
      listeners.delete(event);
    });
    unlistenSpies.push(unlisten);
    return Promise.resolve(unlisten);
  }),
}));

function TestSubscriber({ onSession }: { onSession: (p: unknown) => void }) {
  useTauriEvent("session-changed", onSession);
  return null;
}

describe("useTauriEvent", () => {
  beforeEach(() => {
    listeners.clear();
    unlistenSpies.length = 0;
  });

  it("delivers events and calls unlisten on unmount", async () => {
    const onSession = vi.fn();
    const { unmount } = render(<TestSubscriber onSession={onSession} />);

    await Promise.resolve();
    const cb = listeners.get("session-changed");
    expect(cb).toBeDefined();

    cb?.({ payload: { state: "expired" } });
    expect(onSession).toHaveBeenCalledWith({ state: "expired" });

    unmount();
    expect(unlistenSpies).toHaveLength(1);
    expect(unlistenSpies[0]).toHaveBeenCalledTimes(1);
  });
});

function PositionUpdatesSubscriber() {
  usePositionUpdates();
  return null;
}

describe("usePositionUpdates", () => {
  beforeEach(() => {
    listeners.clear();
    unlistenSpies.length = 0;
  });

  it("writes position-update into the balances and positions cache for that account", async () => {
    const client = createQueryClient();
    render(
      <QueryClientProvider client={client}>
        <PositionUpdatesSubscriber />
      </QueryClientProvider>,
    );
    await Promise.resolve();

    const balances = { account_id: 19816, equity: "125000.00" } as AccountBalances;
    const positions = [
      { account_id: 19816, symbol: "TSLA  270115C00250000", quantity: "2" },
    ] as Position[];
    listeners.get("position-update")?.({
      payload: { at: "2026-12-05T15:00:00Z", balances, positions },
    });

    expect(client.getQueryData(balancesKey(19816))).toEqual(balances);
    const cached = client.getQueryData<Position[]>(positionsKey(19816));
    expect(cached?.[0]?.symbol).toBe("TSLA  270115C00250000");
    expect(client.getQueryData(balancesKey(22070))).toBeUndefined();
  });
});

function PaperUpdatesSubscriber() {
  usePaperUpdates();
  return null;
}

describe("usePaperUpdates", () => {
  beforeEach(() => {
    listeners.clear();
    unlistenSpies.length = 0;
  });

  it("writes paper-update into the paper caches and marks the full lists stale", async () => {
    const client = createQueryClient();
    client.setQueryData(paperKeys.fills, { items: [] });
    render(
      <QueryClientProvider client={client}>
        <PaperUpdatesSubscriber />
      </QueryClientProvider>,
    );
    await Promise.resolve();

    const account = {
      id: "pa-1",
      startingCash: "10000",
      cash: "9700",
      equity: "10000",
      marketValue: "300",
      createdAt: "2026-12-05T15:00:00Z",
      resetCount: 0,
    } satisfies PaperAccount;
    const payload = {
      at: "2026-12-05T15:00:01Z",
      account,
      positions: [] as PaperPosition[],
      openOrders: [] as PaperOrder[],
      recentFills: [],
    } satisfies PaperUpdate;
    listeners.get("paper-update")?.({ payload });

    expect(client.getQueryData(paperKeys.account)).toEqual(account);
    expect(client.getQueryData(paperKeys.positions)).toEqual([]);
    expect(client.getQueryData(paperKeys.openOrders)).toEqual([]);
    expect(client.getQueryState(paperKeys.fills)?.isInvalidated).toBe(true);
  });
});
