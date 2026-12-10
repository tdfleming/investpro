import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  balancesKey,
  paperFillAnnouncement,
  paperKeys,
  planHealthKey,
  positionsKey,
  usePaperUpdates,
  usePositionUpdates,
  useTauriEvent,
} from "./events";
import { useAnnounceStore } from "./announce";
import { createQueryClient } from "./queryClient";
import type {
  AccountBalances,
  Money,
  PaperAccount,
  PaperFill,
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

let paperMoney: Money | undefined = "practice";

function PaperUpdatesSubscriber() {
  usePaperUpdates(() => paperMoney);
  return null;
}

describe("usePaperUpdates", () => {
  beforeEach(() => {
    listeners.clear();
    unlistenSpies.length = 0;
    paperMoney = "practice";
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

  it("refreshes plan health and announces each new recent fill once", async () => {
    const client = createQueryClient();
    client.setQueryData(planHealthKey, { status: "on_track" });
    useAnnounceStore.setState({ message: "", seq: 0 });
    render(
      <QueryClientProvider client={client}>
        <PaperUpdatesSubscriber />
      </QueryClientProvider>,
    );
    await Promise.resolve();
    const account = {
      id: "pa-1",
      startingCash: "10000",
      cash: "9159.44",
      equity: "10000",
      marketValue: "840.56",
      createdAt: "2026-12-05T15:00:00Z",
      resetCount: 0,
    } satisfies PaperAccount;
    const fill = (id: string, side: "BUY" | "SELL", at: string): PaperFill => ({
      id,
      orderId: `pp-${id}`,
      instrumentId: "aapl",
      symbol: "AAPL",
      side,
      quantity: "4",
      price: "210.14",
      at,
    });
    const send = (at: string, recentFills: PaperFill[]) =>
      listeners.get("paper-update")?.({
        payload: { at, account, positions: [], openOrders: [], recentFills },
      });

    // An old fill (from before this run) is not announced; the new one is.
    send("2026-12-05T15:10:00Z", [
      fill("f2", "BUY", "2026-12-05T15:10:00Z"),
      fill("f1", "SELL", "2026-12-05T14:00:00Z"),
    ]);
    expect(client.getQueryState(planHealthKey)?.isInvalidated).toBe(true);
    expect(useAnnounceStore.getState().message).toBe(
      "Practice order filled: Bought 4 AAPL at 210.14.",
    );
    expect(useAnnounceStore.getState().seq).toBe(1);

    // The same fill again (a later cancel) isn't re-announced.
    send("2026-12-05T15:10:30Z", [fill("f2", "BUY", "2026-12-05T15:10:00Z")]);
    expect(useAnnounceStore.getState().seq).toBe(1);
    expect(paperFillAnnouncement(fill("f3", "SELL", "2026-12-05T15:11:00Z"))).toBe(
      "Practice order filled: Sold 4 AAPL at 210.14.",
    );
  });

  it("with real money refreshes the caches but announces no fill, even after a switch back", async () => {
    paperMoney = "real";
    const client = createQueryClient();
    client.setQueryData(planHealthKey, { status: "on_track" });
    useAnnounceStore.setState({ message: "", seq: 0 });
    render(
      <QueryClientProvider client={client}>
        <PaperUpdatesSubscriber />
      </QueryClientProvider>,
    );
    await Promise.resolve();
    const account = {
      id: "pa-1",
      startingCash: "10000",
      cash: "9159.44",
      equity: "10000",
      marketValue: "840.56",
      createdAt: "2026-12-05T15:00:00Z",
      resetCount: 0,
    } satisfies PaperAccount;
    const fill: PaperFill = {
      id: "f1",
      orderId: "pp-f1",
      instrumentId: "aapl",
      symbol: "AAPL",
      side: "BUY",
      quantity: "4",
      price: "210.14",
      at: "2026-12-05T15:10:00Z",
    };
    const send = (at: string) =>
      listeners.get("paper-update")?.({
        payload: { at, account, positions: [], openOrders: [], recentFills: [fill] },
      });

    send("2026-12-05T15:10:00Z");
    expect(client.getQueryData(paperKeys.account)).toEqual(account);
    expect(client.getQueryState(planHealthKey)?.isInvalidated).toBe(true);
    expect(useAnnounceStore.getState().seq).toBe(0);

    // Back to practice: the fill that happened under real money isn't announced late.
    paperMoney = "practice";
    send("2026-12-05T15:10:20Z");
    expect(useAnnounceStore.getState().seq).toBe(0);
  });
});
