// N1-07: Guided navigation and routes (UI_SPEC §10.3), the `mode-changed` swap, ⌘1…⌘7 in
// Guided order, and the top-bar mode / REAL MONEY chips (§10.1).
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Outlet, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { navShortcutIndex } from "../../lib/keyboard";
import { createQueryClient } from "../../lib/queryClient";
import type { ModeState } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { AppRoutes } from "../../routes";
import { ModeChip, RealMoneyChip } from "./ModeChips";
import { refreshMode, useModeStore, useModeSync } from "./modeStore";
import { GUIDED_PRIMARY_ITEMS, SideNav } from "./SideNav";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  modeGet: vi.fn(),
  modeProCheckQuestions: vi.fn(() => new Promise(() => {})),
}));

// The routing under test, not the screens: a light shell (nav + outlet) and stub Pro pages.
vi.mock("./Shell", async () => {
  const { SideNav: Nav } = await import("./SideNav");
  return {
    Shell: () => (
      <>
        <Nav />
        <Outlet />
      </>
    ),
  };
});
vi.mock("../dashboard/PortfolioPage", () => ({ PortfolioPage: () => <h1>Portfolio</h1> }));
vi.mock("../orders/OrdersPage", () => ({ OrdersPage: () => <h1>Orders</h1> }));
vi.mock("../market/InstrumentPage", () => ({ InstrumentPage: () => <h1>Instrument</h1> }));
vi.mock("../settings/SettingsPage", () => ({ SettingsPage: () => <h1>Settings</h1> }));
vi.mock("../today/TodayPage", () => ({ TodayPage: () => <h1>Today</h1> }));
vi.mock("../practice/PracticePage", () => ({ PracticePage: () => <h1>Practice</h1> }));
vi.mock("../discover/DiscoverPage", () => ({ DiscoverPage: () => <h1>Discover</h1> }));
vi.mock("../holdings/HoldingsPage", () => ({ HoldingsPage: () => <h1>Holdings</h1> }));
vi.mock("../trade/TradePage", () => ({ TradePage: () => <h1>Trade</h1> }));
vi.mock("../journal/JournalPage", () => ({ JournalPage: () => <h1>Journal</h1> }));
vi.mock("../learn/LearnPage", () => ({ LearnPage: () => <h1>Learn</h1> }));
vi.mock("../learn/LessonPage", () => ({ LessonPage: () => <h1>Lesson</h1> }));

const GUIDED_PRACTICE: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: ["plan_not_accepted", "check_not_passed"],
  epoch: 0,
};
const GUIDED_REAL: ModeState = { ...GUIDED_PRACTICE, money: "real" };
const PRO: ModeState = {
  mode: "pro",
  money: "real",
  canTurnOnPro: true,
  proBlockers: [],
  proUnlockedAt: "2026-12-10T15:00:00Z",
  epoch: 0,
};

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

/** Like SessionBootstrap: the routes wait for `mode_get`. */
function Harness() {
  useModeSync();
  const loading = useModeStore((s) => s.status === "loading");
  return (
    <>
      {!loading && <AppRoutes />}
      <Where />
    </>
  );
}

const primaryNav = () => screen.getByRole("navigation", { name: "Primary" });

function renderApp(path: string) {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <Harness />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const where = () => screen.getByTestId("where");

function emit(event: string, payload: unknown) {
  act(() => listeners.get(event)?.({ payload }));
}

beforeEach(() => {
  vi.clearAllMocks();
  listeners.clear();
  useModeStore.getState().reset();
});

describe("Guided routes (UI_SPEC §10.3)", () => {
  it("Pro routes redirect to /today; unknown paths and / too", async () => {
    vi.mocked(ipc.modeGet).mockResolvedValue(GUIDED_PRACTICE);
    renderApp("/portfolio");
    expect(await screen.findByRole("heading", { name: "Today" })).toBeInTheDocument();
    expect(where()).toHaveTextContent("/today");
  });

  it.each(["/orders", "/options", "/nowhere", "/"])("%s → /today in Guided", async (path) => {
    vi.mocked(ipc.modeGet).mockResolvedValue(GUIDED_PRACTICE);
    renderApp(path);
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
  });

  it.each([
    ["/discover", "Discover"],
    ["/holdings", "Holdings"],
    ["/trade", "Trade"],
    ["/trade/inst-1", "Trade"],
    ["/journal", "Journal"],
    ["/learn", "Learn"],
    ["/learn/lesson-1", "Lesson"],
    ["/plan", "My plan"],
    ["/practice", "Practice"],
    ["/instrument/inst-1", "Instrument"],
    ["/settings", "Settings"],
    ["/settings/pro-check", "Pro mode check"],
  ])("%s is a Guided route", async (path, heading) => {
    vi.mocked(ipc.modeGet).mockResolvedValue(GUIDED_PRACTICE);
    renderApp(path);
    expect(await screen.findByRole("heading", { name: heading })).toBeInTheDocument();
    expect(where()).toHaveTextContent(path);
  });

  it("/practice redirects to /today with real money", async () => {
    vi.mocked(ipc.modeGet).mockResolvedValue(GUIDED_REAL);
    renderApp("/practice");
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
  });

  it.each(["/today", "/discover", "/plan", "/settings/pro-check"])(
    "%s redirects to /portfolio in Pro",
    async (path) => {
      vi.mocked(ipc.modeGet).mockResolvedValue(PRO);
      renderApp(path);
      expect(await screen.findByRole("heading", { name: "Portfolio" })).toBeInTheDocument();
      expect(where()).toHaveTextContent("/portfolio");
    },
  );

  it("never falls back to Pro when mode_get fails", async () => {
    vi.mocked(ipc.modeGet).mockRejectedValue({ kind: "internal", message: "x" });
    renderApp("/portfolio");
    await waitFor(() => expect(useModeStore.getState().status).toBe("error"));
    // (SessionBootstrap shows the error screen; an unknown mode is never Pro.)
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
    expect(screen.queryByRole("link", { name: "Orders" })).not.toBeInTheDocument();
  });
});

describe("Guided side nav", () => {
  it("lists the Guided items in order, Practice only with practice money", async () => {
    vi.mocked(ipc.modeGet).mockResolvedValue(GUIDED_PRACTICE);
    renderApp("/today");
    expect(await screen.findByRole("link", { name: "Today" })).toBeInTheDocument();
    let nav = primaryNav();
    expect(
      within(nav)
        .getAllByRole("link")
        .map((l) => l.textContent),
    ).toEqual([
      "Today",
      "Discover",
      "Holdings",
      "Trade",
      "Journal",
      "Learn",
      "Practice",
      "Settings",
    ]);
    expect(within(nav).getByRole("link", { name: "Today" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(within(nav).getByRole("link", { name: "Practice" })).toHaveAttribute(
      "aria-keyshortcuts",
      "Meta+7 Control+7",
    );
    expect(within(nav).getByRole("link", { name: "Settings" })).not.toHaveAttribute(
      "aria-keyshortcuts",
    );
    expect(unnamedControls()).toEqual([]);

    emit("mode-changed", GUIDED_REAL);
    nav = primaryNav();
    expect(within(nav).queryByRole("link", { name: "Practice" })).not.toBeInTheDocument();
    expect(within(nav).getByRole("link", { name: "Settings" })).toHaveAttribute(
      "aria-keyshortcuts",
      "Meta+7 Control+7",
    );
  });

  it("mode-changed swaps the navigation and routes to the new home", async () => {
    vi.mocked(ipc.modeGet).mockResolvedValue(GUIDED_PRACTICE);
    renderApp("/settings");
    expect(await screen.findByRole("link", { name: "Today" })).toBeInTheDocument();

    emit("mode-changed", PRO);
    expect(within(primaryNav()).queryByRole("link", { name: "Today" })).not.toBeInTheDocument();
    expect(within(primaryNav()).getByRole("link", { name: "Portfolio" })).toBeInTheDocument();
    expect(within(primaryNav()).getByRole("link", { name: "Alerts" })).toBeInTheDocument();
    await waitFor(() => expect(where()).toHaveTextContent("/portfolio"));

    emit("mode-changed", GUIDED_PRACTICE);
    expect(within(primaryNav()).getByRole("link", { name: "Today" })).toBeInTheDocument();
    expect(within(primaryNav()).queryByRole("link", { name: "Portfolio" })).not.toBeInTheDocument();
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
  });

  it("an event before the launch read wins over the read", async () => {
    let resolve: (s: ModeState) => void = () => {};
    vi.mocked(ipc.modeGet).mockReturnValue(new Promise((r) => (resolve = r)));
    renderApp("/");
    await waitFor(() => expect(listeners.has("mode-changed")).toBe(true));
    emit("mode-changed", { ...PRO, epoch: 1 });
    await act(async () => resolve(GUIDED_PRACTICE));
    expect(useModeStore.getState().state).toEqual({ ...PRO, epoch: 1 });
  });

  it("refreshMode never overwrites a newer state with an older reply", async () => {
    useModeStore.getState().setState({ ...PRO, epoch: 3 });
    vi.mocked(ipc.modeGet).mockResolvedValue({ ...GUIDED_PRACTICE, epoch: 2 });
    await refreshMode();
    expect(useModeStore.getState().state).toEqual({ ...PRO, epoch: 3 });
    vi.mocked(ipc.modeGet).mockResolvedValue({ ...PRO, canTurnOnPro: false, epoch: 3 });
    await refreshMode();
    expect(useModeStore.getState().state?.canTurnOnPro).toBe(false);
  });
});

describe("⌘1…⌘7 in Guided order", () => {
  function renderNav(state: ModeState) {
    useModeStore.getState().setState(state);
    return render(
      <MemoryRouter initialEntries={["/today"]}>
        <SideNav />
        <Where />
      </MemoryRouter>,
    );
  }

  it("follow the Guided nav, Practice at ⌘7 with practice money", async () => {
    const user = userEvent.setup();
    renderNav(GUIDED_PRACTICE);
    for (const [i, item] of GUIDED_PRIMARY_ITEMS.entries()) {
      await user.keyboard(`{Meta>}${i + 1}{/Meta}`);
      expect(where()).toHaveTextContent(item.to);
    }
    await user.keyboard("{Control>}7{/Control}");
    expect(where()).toHaveTextContent("/practice");
    // ⌘8 is not a Guided shortcut.
    await user.keyboard("{Meta>}8{/Meta}");
    expect(where()).toHaveTextContent("/practice");
  });

  it("⌘7 opens Settings with real money (no Practice item)", async () => {
    const user = userEvent.setup();
    renderNav(GUIDED_REAL);
    await user.keyboard("{Meta>}7{/Meta}");
    expect(where()).toHaveTextContent("/settings");
  });

  it("Pro keeps ⌘1…⌘8 on the Pro items", async () => {
    const user = userEvent.setup();
    renderNav(PRO);
    await user.keyboard("{Meta>}8{/Meta}");
    expect(where()).toHaveTextContent("/alerts");
  });

  it("navShortcutIndex", () => {
    const k = (key: string, mods: Partial<KeyboardEvent> = {}) => ({
      key,
      metaKey: true,
      ctrlKey: false,
      altKey: false,
      shiftKey: false,
      ...mods,
    });
    expect(navShortcutIndex(k("1"), 7)).toBe(0);
    expect(navShortcutIndex(k("7"), 7)).toBe(6);
    expect(navShortcutIndex(k("8"), 7)).toBeNull();
    expect(navShortcutIndex(k("0"), 7)).toBeNull();
    expect(navShortcutIndex(k("1", { metaKey: false }), 7)).toBeNull();
    expect(navShortcutIndex(k("1", { metaKey: false, ctrlKey: true }), 7)).toBe(0);
    expect(navShortcutIndex(k("1", { shiftKey: true }), 7)).toBeNull();
    expect(navShortcutIndex(k("1", { altKey: true }), 7)).toBeNull();
  });
});

describe("Top-bar chips (UI_SPEC §10.1)", () => {
  function renderChips() {
    return render(
      <MemoryRouter initialEntries={["/today"]}>
        <ModeChip />
        <RealMoneyChip />
        <Where />
      </MemoryRouter>,
    );
  }

  it("render nothing until the mode is known", () => {
    renderChips();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    expect(screen.queryByText("REAL MONEY")).not.toBeInTheDocument();
  });

  it("mode chip opens Settings → Mode; REAL MONEY only in Guided real", async () => {
    const user = userEvent.setup();
    useModeStore.getState().setState(GUIDED_PRACTICE);
    renderChips();
    const chip = screen.getByRole("button", { name: "Mode: Guided. Change mode" });
    expect(chip).toHaveTextContent("Guided");
    expect(screen.queryByText("REAL MONEY")).not.toBeInTheDocument();

    act(() => useModeStore.getState().setState(GUIDED_REAL));
    expect(screen.getByText("REAL MONEY")).toBeInTheDocument();

    act(() => useModeStore.getState().setState(PRO));
    expect(screen.getByRole("button", { name: "Mode: Pro. Change mode" })).toHaveTextContent("Pro");
    expect(screen.queryByText("REAL MONEY")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Mode: Pro. Change mode" }));
    expect(where()).toHaveTextContent("/settings");
  });
});
