import { act, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionState } from "../../lib/types";
import { Banners, OFFLINE_TEXT } from "./Banners";
import { useSessionStore } from "./sessionStore";

type Handler = (e: { payload: unknown }) => void;
const listeners = new Map<string, Handler>();
const unlistened: string[] = [];

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Handler) => {
    listeners.set(event, cb);
    return Promise.resolve(() => {
      unlistened.push(event);
      listeners.delete(event);
    });
  }),
}));

const NOW = new Date("2026-12-05T12:00:00Z");

function connected(keyExpiresAt?: string): SessionState {
  return {
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [19816],
    selectedAccountId: 19816,
    ...(keyExpiresAt ? { keyExpiresAt } : {}),
  };
}

function daysFromNow(days: number): string {
  return new Date(NOW.getTime() + days * 86_400_000).toISOString();
}

function setup(session: SessionState, build: "mock" | "prod" = "prod") {
  useSessionStore.setState({
    session,
    sessionError: null,
    buildInfo: { version: "0.1.0", build, host: "localhost:4011" },
  });
  return render(
    <MemoryRouter initialEntries={["/portfolio"]}>
      <Routes>
        <Route path="/portfolio" element={<Banners />} />
        <Route path="/connect" element={<h1>Connect page</h1>} />
      </Routes>
    </MemoryRouter>,
  );
}

async function emit(event: string, payload: unknown) {
  await act(async () => {
    const handler = listeners.get(event);
    expect(handler, `listening to ${event}`).toBeDefined();
    handler?.({ payload });
    await Promise.resolve();
  });
}

beforeEach(() => {
  vi.useFakeTimers({ now: NOW, toFake: ["Date", "setTimeout", "clearTimeout"] });
  listeners.clear();
  unlistened.length = 0;
  useSessionStore.getState().reset();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("Banners (UI_SPEC §6.2)", () => {
  it("shows nothing for a healthy prod session", () => {
    const { container } = setup(connected(daysFromNow(60)));
    expect(container).toBeEmptyDOMElement();
  });

  it("401: shows the non-dismissible alert and 'Paste new key' goes to /connect", () => {
    setup({ state: "expired" });
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent(
      "Key expired or revoked. Live updates are paused. Paste a new key to reconnect.",
    );
    expect(alert).toHaveClass("bg-loss-soft");
    expect(screen.queryByRole("button", { name: /dismiss/i })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("link", { name: "Paste new key" }));
    expect(screen.getByRole("heading", { name: "Connect page" })).toBeInTheDocument();
  });

  it("key expiring in ≤ 7 days: shows the amber banner with 'Replace key'", () => {
    setup(connected(daysFromNow(3)));
    const text = screen.getByText("Your API key expires in 3 days.");
    expect(text.parentElement).toHaveClass("bg-live-soft");

    fireEvent.click(screen.getByRole("link", { name: "Replace key" }));
    expect(screen.getByRole("heading", { name: "Connect page" })).toBeInTheDocument();
  });

  it("key expiring in exactly 7 days still warns; 8 days does not", () => {
    const { unmount } = setup(connected(daysFromNow(7)));
    expect(screen.getByText("Your API key expires in 7 days.")).toBeInTheDocument();
    unmount();
    setup(connected(daysFromNow(8)));
    expect(screen.queryByText(/Your API key expires/)).not.toBeInTheDocument();
  });

  it("key expiring tomorrow uses the singular", () => {
    setup(connected(daysFromNow(1)));
    expect(screen.getByText("Your API key expires in 1 day.")).toBeInTheDocument();
  });

  it("no expiry banner when the key has no readable expiry", () => {
    setup(connected());
    expect(screen.queryByText(/Your API key expires/)).not.toBeInTheDocument();
  });

  it("the expiry banner can be dismissed", () => {
    setup(connected(daysFromNow(2)));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss key expiry warning" }));
    expect(screen.queryByText(/Your API key expires/)).not.toBeInTheDocument();
  });

  it("429: rate-limited event shows the banner until `until` passes", async () => {
    setup(connected(daysFromNow(60)));
    expect(screen.queryByText(/rate limiting/)).not.toBeInTheDocument();

    await emit("rate-limited", { until: new Date(NOW.getTime() + 5_000).toISOString() });
    const banner = screen.getByRole("status");
    expect(banner).toHaveTextContent(
      "ClearStreet is rate limiting requests. Updates are slowed down.",
    );
    expect(banner).toHaveClass("bg-live-soft");

    act(() => {
      vi.advanceTimersByTime(4_000);
    });
    expect(screen.getByRole("status")).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(1_500);
    });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("429: a later rate-limited event extends the banner; an earlier one doesn't shorten it", async () => {
    setup(connected(daysFromNow(60)));
    await emit("rate-limited", { until: new Date(NOW.getTime() + 10_000).toISOString() });
    await emit("rate-limited", { until: new Date(NOW.getTime() + 2_000).toISOString() });
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.getByRole("status")).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(6_000);
    });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("429: the rate-limit banner can be dismissed, and a stale event is ignored", async () => {
    setup(connected(daysFromNow(60)));
    await emit("rate-limited", { until: new Date(NOW.getTime() + 5_000).toISOString() });
    fireEvent.click(screen.getByRole("button", { name: "Dismiss rate limit notice" }));
    expect(screen.queryByRole("status")).not.toBeInTheDocument();

    await emit("rate-limited", { until: new Date(NOW.getTime() - 1_000).toISOString() });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("mock build shows the mock banner with no dismiss button", () => {
    setup(connected(daysFromNow(60)), "mock");
    expect(screen.getByText("Mock build: no real orders, sample data.")).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("401 and rate limiting can show together; every button has a name", async () => {
    setup({ state: "expired" }, "mock");
    await emit("rate-limited", { until: new Date(NOW.getTime() + 5_000).toISOString() });
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(screen.getByRole("status")).toBeInTheDocument();
    for (const button of screen.getAllByRole("button")) {
      expect(button).toHaveAccessibleName();
    }
  });

  it("stops listening to rate-limited on unmount", async () => {
    const { unmount } = setup(connected());
    await act(async () => {
      await Promise.resolve();
    });
    unmount();
    expect(unlistened).toContain("rate-limited");
  });
});

describe("403 and offline banners (P8-07)", () => {
  const FORBIDDEN = "ClearStreet says this key isn't allowed to do that. (Trading not permitted)";

  function health(poller: string, state: string, errorKind?: string, message?: string) {
    return {
      poller,
      state,
      ...(errorKind ? { errorKind } : {}),
      ...(message !== undefined ? { message } : {}),
    };
  }

  it("offline: shows while a poller fails with a network error and clears on recovery", async () => {
    setup(connected(daysFromNow(60)));
    await emit("poller-health", health("quotes", "ok"));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();

    await emit("poller-health", health("quotes", "backing_off", "network", "Couldn't reach"));
    await emit("poller-health", health("portfolio", "backing_off", "network", "Couldn't reach"));
    expect(screen.getByRole("status")).toHaveTextContent(OFFLINE_TEXT);

    // One poller recovering isn't enough while another still can't connect.
    await emit("poller-health", health("quotes", "ok"));
    expect(screen.getByText(OFFLINE_TEXT)).toBeInTheDocument();
    await emit("poller-health", health("portfolio", "ok"));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();
  });

  it("offline: other failures (5xx, 429) and Omni don't show it", async () => {
    setup(connected(daysFromNow(60)));
    await emit("poller-health", health("orders", "backing_off", "server", "Problem."));
    await emit("poller-health", health("quotes", "backing_off", "rate_limited", "Slow down."));
    await emit("poller-health", health("omni", "backing_off", "network", "Couldn't reach"));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();
  });

  it("offline: dismissed stays hidden until it clears, then a new outage shows it again", async () => {
    setup(connected(daysFromNow(60)));
    await emit("poller-health", health("clock", "backing_off", "network"));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss connection notice" }));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();
    await emit("poller-health", health("clock", "backing_off", "network"));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();
    await emit("poller-health", health("clock", "ok"));
    await emit("poller-health", health("clock", "backing_off", "network"));
    expect(screen.getByText(OFFLINE_TEXT)).toBeInTheDocument();
  });

  it("403: shows Rust's message as an alert, dismissible, and clears on recovery", async () => {
    setup(connected(daysFromNow(60)));
    await emit("poller-health", health("orders", "backing_off", "forbidden", FORBIDDEN));
    expect(screen.getByRole("alert")).toHaveTextContent(FORBIDDEN);
    fireEvent.click(screen.getByRole("button", { name: "Dismiss permission notice" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await emit("poller-health", health("orders", "ok"));
    await emit("poller-health", health("orders", "backing_off", "forbidden", ""));
    // No message from Rust: the §6.5 default without brackets.
    expect(screen.getByRole("alert")).toHaveTextContent(
      /^ClearStreet says this key isn't allowed to do that\.Dismiss$/,
    );
    await emit("poller-health", health("orders", "ok"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("both hide when the session isn't connected, and pausing clears them", async () => {
    setup(connected(daysFromNow(60)));
    await emit("poller-health", health("portfolio", "backing_off", "network"));
    await emit("poller-health", health("orders", "backing_off", "forbidden", FORBIDDEN));
    expect(screen.getByText(OFFLINE_TEXT)).toBeInTheDocument();
    act(() => useSessionStore.setState({ session: { state: "locked" } }));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();
    expect(screen.queryByText(FORBIDDEN)).not.toBeInTheDocument();
    await emit("poller-health", health("portfolio", "paused"));
    await emit("poller-health", health("orders", "paused"));
    act(() => useSessionStore.setState({ session: connected(daysFromNow(60)) }));
    expect(screen.queryByText(OFFLINE_TEXT)).not.toBeInTheDocument();
    expect(screen.queryByText(FORBIDDEN)).not.toBeInTheDocument();
  });
});
