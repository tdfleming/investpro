// N5-04: "Set an alert" in the coach dock (UI_SPEC §10.9). The coach only fills in the normal
// alert form; nothing is saved until the user presses "Save alert".
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { AlertRule, CoachProposalOf } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { CoachPanel } from "../coach/CoachPanel";
import { clearCoachConversation, useCoachStore } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { deferred, GUIDED_PRACTICE, INST, NEW, ON } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { PNL_REAL_ACCOUNT } from "./alertFormat";
import { ALERT_COPY, alertSuggestion } from "./AlertInWords";
import { NO_ALERTS_TEXT, RUNS_WHILE_OPEN_TEXT } from "./AlertsPage";
import { YOUR_ALERTS } from "./YourAlerts";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachNlAlert: vi.fn(),
  coachAsk: vi.fn(),
  coachCancel: vi.fn(),
  saveAlert: vi.fn(),
  deleteAlert: vi.fn(),
  listAlerts: vi.fn(),
  getPositions: vi.fn(),
  paperGetPositions: vi.fn(),
  paperGetAccount: vi.fn(),
  searchInstruments: vi.fn(),
}));

const PROPOSAL: CoachProposalOf<"alert"> = {
  kind: "alert",
  proposalId: "prop-1",
  rule: {
    instrumentId: INST,
    symbol: "AAPL",
    kind: "price_below",
    value: "180.00",
    repeat: "once",
  },
  name: "Apple Inc.",
  explanation: "Tells you once when Apple trades below $180.",
};
const SAVED: AlertRule = {
  ...PROPOSAL.rule,
  id: "r1",
  enabled: true,
  createdAt: "2026-12-10T15:00:00Z",
  updatedAt: "2026-12-10T15:00:00Z",
};

function renderPanel() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={["/today"]}>
        <CoachPanel />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const button = (name: string) => screen.getByRole("button", { name });

async function suggest(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: "Set an alert" }));
  await user.type(
    await screen.findByLabelText(ALERT_COPY.label),
    "tell me if Apple drops below $180{Enter}",
  );
  return screen.findByRole("region", { name: "SUGGESTED ALERT" });
}

describe("alerts in words", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.coachStatus).mockReset().mockResolvedValue(ON);
    vi.mocked(ipc.coachNlAlert).mockReset().mockResolvedValue(PROPOSAL);
    vi.mocked(ipc.saveAlert).mockReset().mockResolvedValue(SAVED);
    vi.mocked(ipc.listAlerts).mockResolvedValue([]);
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    vi.mocked(ipc.paperGetPositions).mockResolvedValue([]);
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
    useModeStore.getState().setState(GUIDED_PRACTICE);
    useSessionStore.getState().setSession({
      state: "connected",
      host: "mock",
      build: "mock",
      accountIds: [1],
      selectedAccountId: 1,
    });
    act(() => {
      clearCoachConversation();
      useCoachStore.setState({ task: "ask" });
    });
  });

  it("the dock opens on questions; switching asks nothing", async () => {
    const user = userEvent.setup();
    renderPanel();
    const alert = await screen.findByRole("button", { name: "Set an alert" });
    expect(await screen.findByRole("textbox", { name: COACH_COPY.composer })).toBeInTheDocument();
    await user.click(alert);
    expect(await screen.findByLabelText(ALERT_COPY.label)).toHaveAttribute(
      "placeholder",
      ALERT_COPY.placeholder,
    );
    expect(unnamedControls()).toEqual([]);
    await user.click(button("Ask a question"));
    expect(screen.queryByLabelText(ALERT_COPY.label)).not.toBeInTheDocument();
    expect(ipc.coachNlAlert).not.toHaveBeenCalled();
    expect(ipc.coachAsk).not.toHaveBeenCalled();
  });

  it("suggests, opens the filled-in form, and only the user's Save saves", async () => {
    const user = userEvent.setup();
    renderPanel();
    const card = await suggest(user);
    expect(ipc.coachNlAlert).toHaveBeenCalledTimes(1);
    expect(ipc.coachNlAlert).toHaveBeenCalledWith("tell me if Apple drops below $180");
    expect(within(card).getByText(/AAPL · .*180.*Once/)).toBeInTheDocument();
    expect(within(card).getByText(PROPOSAL.explanation)).toBeInTheDocument();
    expect(within(card).getByText(COACH_COPY.suggestOnly)).toBeInTheDocument();
    expect(ipc.saveAlert).not.toHaveBeenCalled();

    await user.click(within(card).getByRole("button", { name: "Review alert" }));
    expect(await screen.findByLabelText(/^Price/)).toHaveValue("180.00");
    expect(ipc.saveAlert).not.toHaveBeenCalled();
    await user.click(button("Save alert"));
    await waitFor(() => expect(ipc.saveAlert).toHaveBeenCalledTimes(1));
    expect(vi.mocked(ipc.saveAlert).mock.calls[0][0]).toMatchObject({
      instrumentId: INST,
      symbol: "AAPL",
      kind: "price_below",
      value: "180.00",
      repeat: "once",
    });
    expect(vi.mocked(ipc.saveAlert).mock.calls[0][0]).not.toHaveProperty("id");
    expect(await screen.findByText(/^Alert saved: AAPL/)).toBeInTheDocument();
    expect(screen.getByText(RUNS_WHILE_OPEN_TEXT)).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "SUGGESTED ALERT" })).not.toBeInTheDocument();
  });

  it("shows ClearStreet's name with the ticker", async () => {
    const user = userEvent.setup();
    renderPanel();
    const card = await suggest(user);
    expect(within(card).getByTestId("instrument-name")).toHaveTextContent("Apple Inc.");
  });

  it("with practice money, says plainly that P&L alerts watch the real account", async () => {
    const pnl: CoachProposalOf<"alert"> = {
      ...PROPOSAL,
      rule: { ...PROPOSAL.rule, kind: "position_pnl_below", value: "-500" },
    };
    vi.mocked(ipc.coachNlAlert).mockResolvedValue(pnl);
    vi.mocked(ipc.listAlerts).mockResolvedValue([
      { ...SAVED, kind: "position_pnl_below", value: "-500" },
      { ...SAVED, id: "r2" },
    ]);
    const user = userEvent.setup();
    const first = renderPanel();
    const card = await suggest(user);
    expect(within(card).getByText(PNL_REAL_ACCOUNT)).toBeInTheDocument();
    // "Your alerts": only the P&L row says it.
    const list = await screen.findByRole("list", { name: YOUR_ALERTS });
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(2));
    const rows = within(list).getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent(PNL_REAL_ACCOUNT);
    expect(rows[1]).not.toHaveTextContent(PNL_REAL_ACCOUNT);
    // The form says it in the field's hint.
    await user.click(within(card).getByRole("button", { name: "Review alert" }));
    expect(await screen.findByLabelText(/^P&L/)).toHaveAccessibleDescription(
      new RegExp(PNL_REAL_ACCOUNT),
    );
    first.unmount();

    // Real money: no such note.
    useModeStore.getState().setState({ ...GUIDED_PRACTICE, money: "real" });
    renderPanel();
    await suggest(user);
    expect(await screen.findByRole("list", { name: YOUR_ALERTS })).toBeInTheDocument();
    expect(screen.queryByText(new RegExp(PNL_REAL_ACCOUNT))).not.toBeInTheDocument();
  });

  it("Cancel saves nothing and keeps the suggestion; Dismiss drops it", async () => {
    const user = userEvent.setup();
    renderPanel();
    await suggest(user);
    await user.click(button("Review alert"));
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("region", { name: "SUGGESTED ALERT" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Set an alert" })).toHaveFocus();
    await user.click(button("Dismiss"));
    expect(screen.queryByRole("region", { name: "SUGGESTED ALERT" })).not.toBeInTheDocument();
    expect(ipc.saveAlert).not.toHaveBeenCalled();
    expect(screen.queryByText(/^Alert saved/)).not.toBeInTheDocument();
  });

  it("a failed save keeps the form and never says it was saved", async () => {
    vi.mocked(ipc.saveAlert).mockRejectedValue({ kind: "internal", message: "Not saved." });
    const user = userEvent.setup();
    renderPanel();
    await suggest(user);
    await user.click(button("Review alert"));
    await user.click(await screen.findByRole("button", { name: "Save alert" }));
    expect(await screen.findByText("Not saved.")).toBeInTheDocument();
    expect(button("Save alert")).toBeInTheDocument();
    expect(screen.queryByText(/^Alert saved/)).not.toBeInTheDocument();
  });

  it("errors: the field's own message, or the coach's, with no retry", async () => {
    vi.mocked(ipc.coachNlAlert)
      .mockRejectedValueOnce({
        kind: "validation",
        message: "Check the highlighted fields.",
        details: { text: "Say which stock and which price." },
      })
      .mockRejectedValueOnce({ kind: "server", message: "Coach unavailable." });
    const user = userEvent.setup();
    renderPanel();
    await user.click(await screen.findByRole("button", { name: "Set an alert" }));
    await user.type(await screen.findByLabelText(ALERT_COPY.label), "x{Enter}");
    expect(await screen.findByText("Say which stock and which price.")).toBeInTheDocument();
    await user.click(button(COACH_COPY.composer));
    expect(await screen.findByText("Coach unavailable.")).toBeInTheDocument();
    expect(ipc.coachNlAlert).toHaveBeenCalledTimes(2);
  });

  it("a mode, money or account change drops the suggestion, also one still on its way", async () => {
    const wait = deferred<typeof PROPOSAL>();
    const user = userEvent.setup();
    renderPanel();
    await suggest(user);
    act(() => clearCoachConversation());
    expect(screen.queryByRole("region", { name: "SUGGESTED ALERT" })).not.toBeInTheDocument();

    vi.mocked(ipc.coachNlAlert).mockReturnValue(wait.promise);
    await user.click(button(COACH_COPY.composer));
    act(() => clearCoachConversation());
    await act(async () => {
      wait.resolve(PROPOSAL);
      await wait.promise;
    });
    expect(alertSuggestion.useStore.getState().proposal).toBeNull();
  });

  describe("Your alerts", () => {
    const CALL: AlertRule = {
      ...SAVED,
      id: "r2",
      instrumentId: "inst-call",
      symbol: "TSLA  261218C00400000",
      kind: "pct_move",
      value: "5",
      repeat: "every_time",
      enabled: false,
    };

    async function openAlerts(user: ReturnType<typeof userEvent.setup>) {
      renderPanel();
      await user.click(screen.getByRole("button", { name: "Set an alert" }));
      return screen.findByRole("region", { name: YOUR_ALERTS });
    }

    beforeEach(() => {
      vi.mocked(ipc.listAlerts).mockReset().mockResolvedValue([SAVED, CALL]);
      vi.mocked(ipc.deleteAlert).mockReset().mockResolvedValue(undefined);
    });

    it("says what each alert watches and whether it is on", async () => {
      const user = userEvent.setup();
      const list = await openAlerts(user);
      const rows = await within(list).findAllByRole("listitem");
      expect(rows[0]).toHaveTextContent(/^AAPL Price below 180\.00 · OnceOnTurn off/);
      expect(rows[1]).toHaveTextContent(/Moves 5% from previous close · Every timeOffTurn on/);
      const symbol = within(rows[1]).getByText((_, el) => el?.textContent === CALL.symbol);
      expect(symbol).toHaveClass("whitespace-pre");
      expect(within(list).getByText(RUNS_WHILE_OPEN_TEXT)).toBeInTheDocument();
      expect(unnamedControls()).toEqual([]);
    });

    it.each([
      ["off", NEW],
      ["over its limit", { ...ON, capReached: true }],
      ["failing", null],
      ["not answering", undefined],
    ])("works with the coach %s, and asks it nothing", async (_, status) => {
      if (status) vi.mocked(ipc.coachStatus).mockResolvedValue(status);
      else if (status === null) {
        vi.mocked(ipc.coachStatus).mockRejectedValue({ kind: "internal", message: "No status." });
      } else vi.mocked(ipc.coachStatus).mockReturnValue(new Promise(() => {}));
      const user = userEvent.setup();
      const list = await openAlerts(user);
      await user.click(
        await within(list).findByRole("button", {
          name: "Turn off alert: AAPL Price below 180.00",
        }),
      );
      expect(ipc.saveAlert).toHaveBeenCalledWith(
        expect.objectContaining({ id: "r1", enabled: false }),
      );
      expect(screen.queryByLabelText(ALERT_COPY.label)).not.toBeInTheDocument();
      expect(ipc.coachNlAlert).not.toHaveBeenCalled();
      expect(ipc.coachAsk).not.toHaveBeenCalled();
    });

    it("turning on sends the whole rule, and the list is read again", async () => {
      vi.mocked(ipc.listAlerts)
        .mockResolvedValueOnce([CALL])
        .mockResolvedValue([{ ...CALL, enabled: true }]);
      const user = userEvent.setup();
      const list = await openAlerts(user);
      await user.click(await within(list).findByRole("button", { name: /^Turn on alert: TSLA/ }));
      expect(ipc.saveAlert).toHaveBeenCalledWith({
        id: "r2",
        instrumentId: "inst-call",
        symbol: "TSLA  261218C00400000",
        kind: "pct_move",
        value: "5",
        repeat: "every_time",
        enabled: true,
      });
      expect(
        await within(list).findByRole("button", { name: /^Turn off alert: TSLA/ }),
      ).toBeInTheDocument();
    });

    it("Delete removes the alert; keeping it in Rust's dialog shows nothing", async () => {
      vi.mocked(ipc.deleteAlert)
        .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Cancelled." })
        .mockResolvedValueOnce(undefined);
      const user = userEvent.setup();
      const list = await openAlerts(user);
      const del = await within(list).findByRole("button", { name: /^Delete alert: AAPL/ });
      await user.click(del);
      await waitFor(() => expect(del).toBeEnabled());
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      expect(within(list).getAllByRole("listitem")).toHaveLength(2);

      vi.mocked(ipc.listAlerts).mockResolvedValue([CALL]);
      await user.click(del);
      await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(1));
      expect(vi.mocked(ipc.deleteAlert).mock.calls.map((c) => c[0])).toEqual(["r1", "r1"]);
      expect(within(list).getByRole("heading", { name: YOUR_ALERTS })).toHaveFocus();
    });

    it("a failed change shows Rust's message and keeps the alert", async () => {
      vi.mocked(ipc.saveAlert).mockRejectedValue({ kind: "internal", message: "Not changed." });
      const user = userEvent.setup();
      const list = await openAlerts(user);
      await user.click(await within(list).findByRole("button", { name: /^Turn off alert: AAPL/ }));
      expect(await within(list).findByRole("alert")).toHaveTextContent("Not changed.");
      expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    });

    it("loading, empty, and an error with Retry", async () => {
      vi.mocked(ipc.listAlerts).mockReturnValue(new Promise(() => {}));
      const user = userEvent.setup();
      const first = renderPanel();
      await user.click(screen.getByRole("button", { name: "Set an alert" }));
      expect(screen.getByTestId("your-alerts-loading")).toBeInTheDocument();
      first.unmount();

      vi.mocked(ipc.listAlerts)
        .mockRejectedValueOnce({ kind: "internal", message: "Can't read alerts." })
        .mockResolvedValue([]);
      renderPanel();
      expect(await screen.findByText("Can't read alerts.")).toBeInTheDocument();
      expect(screen.queryByText(NO_ALERTS_TEXT)).not.toBeInTheDocument();
      await user.click(button("Retry"));
      expect(await screen.findByText(NO_ALERTS_TEXT)).toBeInTheDocument();
    });

    it('a new alert joins the list; deleting it takes back "Alert saved"', async () => {
      vi.mocked(ipc.listAlerts).mockResolvedValue([]);
      const user = userEvent.setup();
      renderPanel();
      await suggest(user);
      expect(await screen.findByText(NO_ALERTS_TEXT)).toBeInTheDocument();
      await user.click(button("Review alert"));
      vi.mocked(ipc.listAlerts).mockResolvedValue([SAVED]);
      await user.click(await screen.findByRole("button", { name: "Save alert" }));
      const del = await screen.findByRole("button", { name: /^Delete alert: AAPL/ });
      expect(screen.getByText(/^Alert saved/)).toBeInTheDocument();
      vi.mocked(ipc.listAlerts).mockResolvedValue([]);
      await user.click(del);
      await waitFor(() => expect(screen.queryByText(/^Alert saved/)).not.toBeInTheDocument());
    });
  });
});
