// N1-07: Settings → Mode (UI_SPEC §10.11). Rust decides; the card shows what Rust returns.
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { ModeState } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useModeStore } from "../shell/modeStore";
import { ModeCardBody, MODE_COPY } from "./ModeCard";

vi.mock("../../lib/ipc", () => ({
  modeSetPro: vi.fn(),
  modeSetGuided: vi.fn(),
  modeSetMoney: vi.fn(),
}));

const GUIDED_PRACTICE: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: ["plan_not_accepted", "check_not_passed"],
  epoch: 0,
};
const GUIDED_REAL: ModeState = { ...GUIDED_PRACTICE, money: "real" };
const READY: ModeState = { ...GUIDED_PRACTICE, canTurnOnPro: true, proBlockers: [] };
const PRO: ModeState = {
  mode: "pro",
  money: "real",
  canTurnOnPro: true,
  proBlockers: [],
  epoch: 0,
};

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

function renderCard(state: ModeState | null) {
  if (state) useModeStore.getState().setState(state);
  return render(
    <MemoryRouter initialEntries={["/settings"]}>
      <ModeCardBody />
      <Where />
    </MemoryRouter>,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  useModeStore.getState().reset();
});

describe("ModeCard", () => {
  it("renders nothing until the mode is known", () => {
    const { container } = renderCard(null);
    expect(container.querySelector("button")).toBeNull();
  });

  it("Guided practice: copy, blockers and Take the check", async () => {
    const user = userEvent.setup();
    renderCard(GUIDED_PRACTICE);
    expect(screen.getByText("You're in Guided mode with practice money.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use real money…" })).toBeEnabled();
    const pro = screen.getByRole("button", { name: "Turn on Pro mode…" });
    expect(pro).toBeDisabled();
    expect(pro).toHaveAccessibleDescription("Accept your plan first.");
    expect(unnamedControls()).toEqual([]);

    await user.click(screen.getByRole("button", { name: "Take the check" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/settings/pro-check");
  });

  it("shows the check blocker once the plan is accepted", () => {
    renderCard({ ...GUIDED_PRACTICE, proBlockers: ["check_not_passed"] });
    expect(screen.getByRole("button", { name: "Turn on Pro mode…" })).toHaveAccessibleDescription(
      "Pass the Pro mode check first.",
    );
    expect(screen.getByRole("button", { name: "Take the check" })).toBeInTheDocument();
  });

  it("no Take the check when only the plan blocks", () => {
    renderCard({ ...GUIDED_PRACTICE, proBlockers: ["plan_not_accepted"] });
    expect(screen.getByText("Accept your plan first.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Take the check" })).not.toBeInTheDocument();
  });

  it("Use real money… calls mode_set_money('real') and shows Rust's state", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockResolvedValue(GUIDED_REAL);
    renderCard(GUIDED_PRACTICE);
    await user.click(screen.getByRole("button", { name: "Use real money…" }));
    expect(ipc.modeSetMoney).toHaveBeenCalledWith("real");
    expect(await screen.findByText("You're in Guided mode with real money.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Use practice money" }));
    expect(ipc.modeSetMoney).toHaveBeenLastCalledWith("practice");
  });

  it("the dialog's safe button changes nothing and shows no error", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockRejectedValue({
      kind: "cancelled_by_user",
      message: "Cancelled.",
    });
    renderCard(GUIDED_PRACTICE);
    await user.click(screen.getByRole("button", { name: "Use real money…" }));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Use real money…" })).toBeEnabled(),
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(useModeStore.getState().state).toEqual(GUIDED_PRACTICE);
  });

  it("Turn on Pro mode… when allowed; a blocked error is shown", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetPro).mockRejectedValueOnce({
      kind: "blocked",
      message: "Accept your plan first.",
    });
    renderCard(READY);
    const pro = screen.getByRole("button", { name: "Turn on Pro mode…" });
    expect(pro).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Take the check" })).not.toBeInTheDocument();
    await user.click(pro);
    expect(await screen.findByRole("alert")).toHaveTextContent("Accept your plan first.");

    vi.mocked(ipc.modeSetPro).mockResolvedValueOnce(PRO);
    await user.click(pro);
    expect(await screen.findByText(MODE_COPY.pro)).toBeInTheDocument();
  });

  it("Pro: 'You're in Pro mode.' + Back to Guided mode (no dialog)", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetGuided).mockResolvedValue(GUIDED_PRACTICE);
    renderCard(PRO);
    expect(screen.getByText("You're in Pro mode.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Use real money…" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Back to Guided mode" }));
    expect(ipc.modeSetGuided).toHaveBeenCalledTimes(1);
    expect(
      await screen.findByText("You're in Guided mode with practice money."),
    ).toBeInTheDocument();
  });

  it("once Pro was unlocked: a plain Switch to Pro mode button, no blockers or check", async () => {
    const user = userEvent.setup();
    const unlocked: ModeState = {
      ...GUIDED_REAL,
      canTurnOnPro: true,
      proBlockers: [],
      proUnlockedAt: "2026-12-10T15:00:00Z",
      epoch: 4,
    };
    vi.mocked(ipc.modeSetPro).mockResolvedValue({ ...PRO, epoch: 5 });
    renderCard(unlocked);
    expect(screen.queryByRole("button", { name: "Turn on Pro mode…" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Take the check" })).not.toBeInTheDocument();
    expect(screen.queryByText("Accept your plan first.")).not.toBeInTheDocument();
    const sw = screen.getByRole("button", { name: "Switch to Pro mode" });
    expect(sw).toBeEnabled();
    await user.click(sw);
    expect(ipc.modeSetPro).toHaveBeenCalledTimes(1);
    expect(await screen.findByText(MODE_COPY.pro)).toBeInTheDocument();
  });

  it("follows mode-changed state from the store", () => {
    renderCard(GUIDED_PRACTICE);
    act(() => useModeStore.getState().setState(PRO));
    expect(screen.getByText("You're in Pro mode.")).toBeInTheDocument();
  });
});
