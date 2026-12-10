// Settings cards added in P8-03 (Account, Trading, Polling, About) and the P8-04
// status-bar update notice.
import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DataTable } from "../../components";
import { DensityContext } from "../../components/density";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Settings } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useSessionStore } from "../shell/sessionStore";
import { ABOUT_CARD_TITLE, AboutSettings, LOGS_HINT, OPEN_LOGS_BUTTON } from "./AboutSettings";
import {
  ACCOUNT_HINT,
  AccountSettings,
  DISCONNECT_BUTTON,
  NOT_CONNECTED,
  REPLACE_BUTTON,
} from "./AccountSettings";
import { describeInterval, fmtInterval, PollingSettings, POLLING_NOTE } from "./PollingSettings";
import { SettingsPage } from "./SettingsPage";
import {
  DEFAULTS_HINT,
  DENSITY_LABEL,
  ORDER_TYPE_LABEL,
  TIF_LABEL,
  TradingSettings,
} from "./TradingSettings";
import { noticeLabel, UPDATE_NOTICE, UpdateNotice } from "./UpdateNotice";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getSettings: vi.fn(),
  updateSettings: vi.fn(),
  listAccounts: vi.fn(),
  getBalances: vi.fn(),
  setLiveTrading: vi.fn(),
  forgetKey: vi.fn(),
  getPollIntervals: vi.fn(),
  openLogsFolder: vi.fn(),
  getAvailableUpdate: vi.fn(),
  checkForUpdate: vi.fn(),
  installUpdate: vi.fn(),
  omniEntitlementStatus: vi.fn(() => new Promise(() => {})),
}));

const SETTINGS: Settings = {
  density: "compact",
  defaultOrderType: "LIMIT",
  defaultTif: "DAY",
  notificationsAlerts: true,
  notificationsExpiry: true,
  trayMode: false,
  omniDockWidth: 460,
  safetyTourSeen: true,
};

const INTERVALS: ipc.PollInterval[] = [
  { poller: "quotes", openMs: 3000, closedMs: 60000 },
  { poller: "portfolio", openMs: 10000, closedMs: 300000 },
  { poller: "orders", openMs: 30000, closedMs: 30000, busyMs: 2000 },
  { poller: "omni", openMs: 60000, closedMs: 60000, busyMs: 1000, busyMaxMs: 5000 },
  { poller: "clock", openMs: 60000, closedMs: 60000 },
];

function Where() {
  const loc = useLocation();
  return <p data-testid="where">{`${loc.pathname}${loc.hash}`}</p>;
}

function renderAt(ui: ReactNode, client: QueryClient = createQueryClient(), path = "/settings") {
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="*" element={ui} />
        </Routes>
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return client;
}

beforeEach(() => {
  vi.clearAllMocks();
  listeners.clear();
  useSessionStore.getState().reset();
  useSessionStore
    .getState()
    .setBuildInfo({ version: "0.1.1", build: "mock", host: "localhost:4011" });
  vi.mocked(ipc.getSettings).mockResolvedValue(SETTINGS);
  vi.mocked(ipc.getPollIntervals).mockResolvedValue(INTERVALS);
  vi.mocked(ipc.getAvailableUpdate).mockResolvedValue(null);
  vi.mocked(ipc.listAccounts).mockResolvedValue([]);
  vi.mocked(ipc.getBalances).mockReturnValue(new Promise(() => {}));
});

const connect = (over: object = {}) =>
  useSessionStore.getState().setSession({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [19816],
    selectedAccountId: 19816,
    ...over,
  });

describe("Account card", () => {
  it("shows the connected account without the key, and the key's expiry", async () => {
    connect({ keyExpiresAt: "2099-01-31T00:00:00Z" });
    vi.mocked(ipc.listAccounts).mockResolvedValue([
      { id: 19816, subtype: "MARGIN" } as Awaited<ReturnType<typeof ipc.listAccounts>>[number],
    ]);
    renderAt(<AccountSettings />);
    expect(await screen.findByText("Margin · ••••9816")).toBeInTheDocument();
    expect(screen.getByText("localhost:4011")).toBeInTheDocument();
    expect(screen.getByText(/^2099-01-31 \(in \d+ days\)$/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: REPLACE_BUTTON })).toHaveAccessibleDescription(
      ACCOUNT_HINT,
    );
  });

  it("Replace turns live trading off first, then opens Connect", async () => {
    const user = userEvent.setup();
    connect();
    vi.mocked(ipc.setLiveTrading).mockResolvedValue(false);
    renderAt(<AccountSettings />);
    await user.click(screen.getByRole("button", { name: REPLACE_BUTTON }));
    expect(ipc.setLiveTrading).toHaveBeenCalledWith(false);
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/connect"));
  });

  it("Replace stays put and says so if live trading can't be turned off", async () => {
    const user = userEvent.setup();
    connect();
    vi.mocked(ipc.setLiveTrading).mockRejectedValue({ kind: "internal", message: "Nope." });
    renderAt(<AccountSettings />);
    await user.click(screen.getByRole("button", { name: REPLACE_BUTTON }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Nope.");
    expect(screen.getByTestId("where")).toHaveTextContent("/settings");
  });

  it("Disconnect calls forget_key; the safe button changes nothing", async () => {
    const user = userEvent.setup();
    connect();
    vi.mocked(ipc.forgetKey)
      .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Cancelled." })
      .mockResolvedValueOnce({ state: "no_key" });
    const client = renderAt(<AccountSettings />);
    client.setQueryData(["balances", 19816], { account_id: 19816 });

    await user.click(screen.getByRole("button", { name: DISCONNECT_BUTTON }));
    expect(ipc.forgetKey).toHaveBeenCalledTimes(1);
    await waitFor(() =>
      expect(screen.getByRole("button", { name: DISCONNECT_BUTTON })).toBeEnabled(),
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(useSessionStore.getState().session?.state).toBe("connected");

    await user.click(screen.getByRole("button", { name: DISCONNECT_BUTTON }));
    await waitFor(() => expect(useSessionStore.getState().session).toEqual({ state: "no_key" }));
    expect(client.getQueryData(["balances", 19816])).toBeUndefined();
    expect(ipc.setLiveTrading).not.toHaveBeenCalled();
  });

  it("says when nothing is connected", () => {
    useSessionStore.getState().setSession({ state: "expired" });
    renderAt(<AccountSettings />);
    expect(screen.getByText(NOT_CONNECTED)).toBeInTheDocument();
  });
});

describe("Trading card", () => {
  it("saves density, default order type and TIF", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.updateSettings).mockImplementation((patch) =>
      Promise.resolve({ ...SETTINGS, ...patch }),
    );
    renderAt(<TradingSettings />);
    const group = await screen.findByRole("group", { name: DENSITY_LABEL });
    await user.click(within(group).getByRole("button", { name: "Comfortable" }));
    expect(ipc.updateSettings).toHaveBeenCalledWith({ density: "comfortable" });

    const type = screen.getByLabelText(ORDER_TYPE_LABEL);
    expect(type).toHaveValue("LIMIT");
    expect(type).toHaveAccessibleDescription(DEFAULTS_HINT);
    await user.selectOptions(type, "Market");
    expect(ipc.updateSettings).toHaveBeenLastCalledWith({ defaultOrderType: "MARKET" });

    await user.selectOptions(screen.getByLabelText(TIF_LABEL), "Good till cancel");
    expect(ipc.updateSettings).toHaveBeenLastCalledWith({ defaultTif: "GOOD_TILL_CANCEL" });
    await waitFor(() => expect(screen.getByLabelText(TIF_LABEL)).toHaveValue("GOOD_TILL_CANCEL"));
  });

  it("shows Rust's refusal", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.updateSettings).mockRejectedValue({
      kind: "validation",
      message: "Unknown time in force.",
    });
    renderAt(<TradingSettings />);
    await user.selectOptions(await screen.findByLabelText(TIF_LABEL), "At open");
    expect(await screen.findByRole("alert")).toHaveTextContent("Unknown time in force.");
  });
});

describe("DataTable density from settings", () => {
  const table = (density?: "compact" | "comfortable") => (
    <DataTable
      columns={[{ key: "a", header: "A", cell: (r: { id: string }) => r.id }]}
      rows={[{ id: "1" }]}
      rowKey={(r) => r.id}
      density={density}
    />
  );

  it("comfortable in settings makes every table comfortable; a table may ask for more", () => {
    const { rerender } = render(
      <DensityContext.Provider value="comfortable">{table()}</DensityContext.Provider>,
    );
    expect(screen.getAllByRole("row")[1].className).toContain("h-11");
    rerender(
      <DensityContext.Provider value="comfortable">{table("compact")}</DensityContext.Provider>,
    );
    expect(screen.getAllByRole("row")[1].className).toContain("h-11");
    rerender(
      <DensityContext.Provider value="compact">{table("comfortable")}</DensityContext.Provider>,
    );
    expect(screen.getAllByRole("row")[1].className).toContain("h-11");
    rerender(<DensityContext.Provider value="compact">{table()}</DensityContext.Provider>);
    expect(screen.getAllByRole("row")[1].className).toContain("h-9");
  });
});

describe("Polling card", () => {
  it("formats intervals", () => {
    expect(fmtInterval(3000)).toBe("3 s");
    expect(fmtInterval(60000)).toBe("60 s");
    expect(fmtInterval(300000)).toBe("5 min");
    expect(describeInterval(INTERVALS[0])).toBe(
      "3 s while the market is open, 60 s when it's closed",
    );
    expect(describeInterval(INTERVALS[2])).toBe("2 s while you have open orders; otherwise 30 s");
    expect(describeInterval(INTERVALS[3])).toBe(
      "1 s while an answer is coming in, slowing to 5 s; otherwise 60 s",
    );
    expect(describeInterval(INTERVALS[4])).toBe("60 s");
  });

  it("lists every poller from Rust, read-only", async () => {
    renderAt(<PollingSettings />);
    expect(await screen.findByText("Market clock")).toBeInTheDocument();
    expect(
      screen.getByText("10 s while the market is open, 5 min when it's closed"),
    ).toBeInTheDocument();
    expect(screen.getByText(POLLING_NOTE)).toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(ipc.getPollIntervals).toHaveBeenCalledTimes(1);
  });
});

describe("About card", () => {
  it("shows version and build, and opens the logs folder (no path from the UI)", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.openLogsFolder).mockResolvedValue(undefined);
    renderAt(<AboutSettings />);
    expect(screen.getByText("0.1.1")).toBeInTheDocument();
    expect(screen.getByText("Mock build · localhost:4011")).toBeInTheDocument();
    const button = screen.getByRole("button", { name: OPEN_LOGS_BUTTON });
    expect(button).toHaveAccessibleDescription(LOGS_HINT);
    await user.click(button);
    expect(ipc.openLogsFolder).toHaveBeenCalledWith();
  });

  it("shows a failure", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.openLogsFolder).mockRejectedValue({
      kind: "internal",
      message: "Couldn't open the logs folder.",
    });
    renderAt(<AboutSettings />);
    await user.click(screen.getByRole("button", { name: OPEN_LOGS_BUTTON }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't open the logs folder.");
  });
});

describe("Update notice (P8-04)", () => {
  it("shows nothing without an offer (always the case in the mock build)", async () => {
    renderAt(<UpdateNotice />);
    await waitFor(() => expect(ipc.getAvailableUpdate).toHaveBeenCalled());
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
  });

  it("appears on update-available and links to Settings → Updates; never installs", async () => {
    const user = userEvent.setup();
    renderAt(<UpdateNotice />, createQueryClient(), "/portfolio");
    await waitFor(() => expect(listeners.has("update-available")).toBe(true));
    await act(async () => {
      listeners.get("update-available")?.({
        payload: { available: true, currentVersion: "0.1.1", version: "0.2.0" },
      });
    });
    const link = await screen.findByRole("link", { name: noticeLabel("0.2.0") });
    expect(link).toHaveTextContent(UPDATE_NOTICE);
    await user.click(link);
    expect(screen.getByTestId("where")).toHaveTextContent("/settings#updates");
    expect(ipc.installUpdate).not.toHaveBeenCalled();
    expect(ipc.checkForUpdate).not.toHaveBeenCalled();
  });

  it("uses the offer Rust remembered from launch", async () => {
    vi.mocked(ipc.getAvailableUpdate).mockResolvedValue({
      available: true,
      currentVersion: "0.1.1",
      version: "0.2.0",
    });
    renderAt(<UpdateNotice />);
    expect(await screen.findByRole("link", { name: noticeLabel("0.2.0") })).toBeInTheDocument();
  });
});

describe("Settings page", () => {
  it("has every §5.10 card and no 'later phase' line", async () => {
    connect();
    renderAt(<SettingsPage />);
    for (const name of [
      "Account",
      "Trading",
      "Polling",
      "Notifications",
      "Omni",
      "Updates",
      ABOUT_CARD_TITLE,
    ]) {
      expect(screen.getByRole("region", { name })).toBeInTheDocument();
    }
    expect(screen.queryByText(/later phase/)).not.toBeInTheDocument();
    await screen.findByText("Market clock");
    expect(unnamedControls()).toEqual([]);
  });

  it("the #updates link focuses the Updates card with the launch offer", async () => {
    vi.mocked(ipc.getAvailableUpdate).mockResolvedValue({
      available: true,
      currentVersion: "0.1.1",
      version: "0.2.0",
    });
    useSessionStore.getState().setBuildInfo({
      version: "0.1.1",
      build: "prod",
      host: "api.clearstreet.com",
    });
    connect();
    renderAt(<SettingsPage />, createQueryClient(), "/settings#updates");
    const card = screen.getByRole("region", { name: "Updates" });
    await waitFor(() => expect(card).toHaveFocus());
    expect(await within(card).findByText("InvestPro 0.2.0 is available.")).toBeInTheDocument();
  });
});
