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
import { ALERT_COPY, alertSuggestion } from "./AlertInWords";
import { RUNS_WHILE_OPEN_TEXT } from "./AlertsPage";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachNlAlert: vi.fn(),
  coachAsk: vi.fn(),
  coachCancel: vi.fn(),
  saveAlert: vi.fn(),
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
    expect(screen.getByRole("textbox", { name: COACH_COPY.composer })).toBeInTheDocument();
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

  it("coach off: only the way to set it up", async () => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    renderPanel();
    expect(await screen.findByRole("button", { name: COACH_COPY.setUp })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Set an alert" })).not.toBeInTheDocument();
  });
});
