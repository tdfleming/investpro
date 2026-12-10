// N2-03: welcome step 4 "Start with practice money?" (UI_SPEC §10.2). Practice is
// pre-selected and keeps practice money; real money goes through `mode_set_money('real')`
// (Rust raises the native dialog; its safe button is `cancelled_by_user`).
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { ModeState, PaperAccount } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useModeStore } from "../shell/modeStore";
import { MoneyStep } from "./MoneyStep";

vi.mock("../../lib/ipc", () => ({
  modeSetMoney: vi.fn(),
  paperGetAccount: vi.fn(),
  paperCreateAccount: vi.fn(),
}));

const ACCOUNT: PaperAccount = {
  id: "pa-1",
  startingCash: "10000",
  cash: "10000",
  equity: "10000",
  marketValue: "0",
  createdAt: "2026-12-10T15:00:00Z",
  resetCount: 0,
};

const GUIDED_PRACTICE: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: ["check_not_passed"],
  epoch: 0,
};
const GUIDED_REAL: ModeState = { ...GUIDED_PRACTICE, money: "real", epoch: 1 };

const onDone = vi.fn();

function renderStep() {
  return render(
    <>
      <h1 id="title">Start with practice money?</h1>
      <MoneyStep labelledBy="title" onDone={onDone} />
    </>,
  );
}

const practice = () => screen.getByRole("radio", { name: "Practice (recommended)" });
const real = () => screen.getByRole("radio", { name: "Real money" });
const finish = () => screen.getByRole("button", { name: "Finish" });
const amount = () => screen.getByRole("textbox", { name: /Choose your practice amount/ });

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
  vi.mocked(ipc.paperCreateAccount).mockResolvedValue(ACCOUNT);
  useModeStore.getState().setState(GUIDED_PRACTICE);
});

describe("Welcome step 4: practice or real money", () => {
  it("shows the exact copy, practice pre-selected, a named group", () => {
    renderStep();
    expect(screen.getByRole("group", { name: "Start with practice money?" })).toBeInTheDocument();
    expect(practice()).toBeChecked();
    expect(real()).not.toBeChecked();
    expect(practice()).toHaveAccessibleDescription(
      "Trade with pretend money and live prices. Nothing is sent to ClearStreet. Switch to real money any time.",
    );
    expect(real()).toHaveAccessibleDescription(
      "Trades use your ClearStreet account. Every order still needs your confirmation.",
    );
    expect(unnamedControls()).toEqual([]);
  });

  it("practice keeps practice money: no command, then Today", async () => {
    const user = userEvent.setup();
    renderStep();
    await user.click(finish());
    expect(ipc.modeSetMoney).not.toHaveBeenCalled();
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(useModeStore.getState().state?.money).toBe("practice");
  });

  it("practice asks for the amount ($10,000 default) and creates the account with it", async () => {
    const user = userEvent.setup();
    renderStep();
    const input = amount();
    expect(input).toHaveValue("10000");
    expect(input).toHaveAccessibleDescription("Whole dollars, from $1,000 to $1,000,000.");
    await user.clear(input);
    await user.type(input, "25000");
    await user.click(finish());
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(ipc.paperCreateAccount).toHaveBeenCalledWith("25000");
    expect(unnamedControls()).toEqual([]);
  });

  it("an amount out of range is caught before Rust", async () => {
    const user = userEvent.setup();
    renderStep();
    await user.clear(amount());
    await user.type(amount(), "500");
    await user.click(finish());
    expect(amount()).toHaveAccessibleDescription(
      "Whole dollars, from $1,000 to $1,000,000. Choose a whole-dollar amount from $1,000 to $1,000,000.",
    );
    expect(amount()).toHaveAttribute("aria-invalid", "true");
    expect(ipc.paperCreateAccount).not.toHaveBeenCalled();
    expect(onDone).not.toHaveBeenCalled();
  });

  it("Rust's startingCash error lands on the amount field", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.paperCreateAccount).mockRejectedValue({
      kind: "validation",
      message: "Some fields need attention.",
      details: { startingCash: "Use whole dollars." },
    });
    renderStep();
    await user.click(finish());
    expect(await screen.findByText("Use whole dollars.")).toBeInTheDocument();
    expect(onDone).not.toHaveBeenCalled();
  });

  it("an existing practice account is kept: no amount, no create", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(ACCOUNT);
    renderStep();
    await waitFor(() =>
      expect(screen.queryByLabelText(/Choose your practice amount/)).not.toBeInTheDocument(),
    );
    await user.click(finish());
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(ipc.paperCreateAccount).not.toHaveBeenCalled();
  });

  it("practice with real money switches back (no dialog in Rust), then creates the account", async () => {
    const user = userEvent.setup();
    useModeStore.getState().setState(GUIDED_REAL);
    vi.mocked(ipc.modeSetMoney).mockResolvedValue({ ...GUIDED_PRACTICE, epoch: 2 });
    renderStep();
    // Paper commands are blocked with real money: nothing read before the switch.
    expect(ipc.paperGetAccount).not.toHaveBeenCalled();
    await user.click(finish());
    expect(ipc.modeSetMoney).toHaveBeenCalledWith("practice");
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(ipc.paperCreateAccount).toHaveBeenCalledWith("10000");
    expect(useModeStore.getState().state?.money).toBe("practice");
  });

  it("real money hides the amount and never creates a practice account", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockResolvedValue(GUIDED_REAL);
    renderStep();
    await user.click(real());
    expect(screen.queryByLabelText(/Choose your practice amount/)).not.toBeInTheDocument();
    await user.click(finish());
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(ipc.paperCreateAccount).not.toHaveBeenCalled();
  });

  it("real money calls mode_set_money('real') and applies the returned state", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockResolvedValue(GUIDED_REAL);
    renderStep();
    await user.click(real());
    expect(real()).toBeChecked();
    await user.click(finish());
    expect(ipc.modeSetMoney).toHaveBeenCalledWith("real");
    await waitFor(() => expect(onDone).toHaveBeenCalledTimes(1));
    expect(useModeStore.getState().state?.money).toBe("real");
  });

  it("the dialog's safe button (cancelled_by_user) stays on the step, nothing shown", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockRejectedValue({
      kind: "cancelled_by_user",
      message: "Cancelled.",
    });
    renderStep();
    await user.click(real());
    await user.click(finish());
    await waitFor(() => expect(finish()).toBeEnabled());
    expect(onDone).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(real()).toBeChecked();
    expect(useModeStore.getState().state?.money).toBe("practice");
  });

  it("other errors show Rust's message and stay on the step", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockRejectedValue({
      kind: "not_connected",
      message: "Connect your ClearStreet account first.",
    });
    renderStep();
    await user.click(real());
    await user.click(finish());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Connect your ClearStreet account first.",
    );
    expect(onDone).not.toHaveBeenCalled();
  });

  it("Finish is disabled while Rust's dialog is open", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockReturnValue(new Promise(() => {}));
    renderStep();
    await user.click(real());
    await user.click(finish());
    expect(finish()).toBeDisabled();
    expect(ipc.modeSetMoney).toHaveBeenCalledTimes(1);
  });
});
