// N6-03: "Graduate to real money" (UI_SPEC §10.7): Rust's checklist with done state and detail,
// a suggestion only (the switch never waits on it), and Rust's "Use real money?" dialog.
import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Graduation } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { GUIDED_PRACTICE, GUIDED_REAL } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { GraduationCard } from "./GraduationCard";

vi.mock("../../lib/ipc", () => ({
  learnGraduation: vi.fn(),
  modeSetMoney: vi.fn(),
}));

const SOME: Graduation = {
  items: [
    { id: "plan_accepted", done: true, detail: "You accepted your plan." },
    { id: "practice_trades", done: false, detail: "2 of 5 practice trades" },
    { id: "rebalance_done", done: false, detail: "No practice rebalance yet." },
    { id: "basics_done", done: true, detail: "2 of 2 basics lessons" },
  ],
};

const never = <T,>() => new Promise<T>(() => {});

function renderCard() {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <GraduationCard />
    </QueryClientProvider>,
  );
}

const card = () => screen.getByRole("region", { name: "Graduate to real money" });
const switchButton = () => screen.getByRole("button", { name: "Switch to real money…" });

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(ipc.learnGraduation).mockResolvedValue(SOME);
  useModeStore.getState().reset();
  useModeStore.getState().setState(GUIDED_PRACTICE);
});

describe("GraduationCard", () => {
  it("lists the four items with their state (not only a tick) and Rust's detail", async () => {
    renderCard();
    const list = await screen.findByTestId("graduation-list");
    const items = within(list).getAllByRole("listitem");
    expect(
      items.map((li) => li.firstElementChild?.nextElementSibling?.firstElementChild?.textContent),
    ).toEqual([
      "Accept your plan (Done)",
      "Make 5 practice trades with a reason (Not yet)",
      "Do one rebalance (Not yet)",
      "Finish the basics lessons (Done)",
    ]);
    expect(items.map((li) => li.dataset.done)).toEqual(["true", "false", "false", "true"]);
    expect(within(list).getByText("2 of 5 practice trades")).toBeInTheDocument();
    expect(
      within(card()).getByText("This is a suggestion. You decide when you're ready."),
    ).toBeInTheDocument();
    expect(unnamedControls()).toEqual([]);
  });

  it("a suggestion, never a gate: the switch works with items left", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockResolvedValue(GUIDED_REAL);
    renderCard();
    await screen.findByTestId("graduation-list");
    expect(switchButton()).toBeEnabled();
    await user.click(switchButton());
    expect(ipc.modeSetMoney).toHaveBeenCalledWith("real");
    expect(useModeStore.getState().state?.money).toBe("real");
  });

  it("the dialog's safe button changes nothing and shows nothing", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockRejectedValue({ kind: "cancelled_by_user", message: "x" });
    renderCard();
    await user.click(switchButton());
    expect(ipc.modeSetMoney).toHaveBeenCalledTimes(1);
    expect(useModeStore.getState().state?.money).toBe("practice");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(switchButton()).toBeEnabled();
  });

  it("another error shows Rust's message", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeSetMoney).mockRejectedValue({
      kind: "not_connected",
      message: "Connect an account first.",
    });
    renderCard();
    await user.click(switchButton());
    expect(await screen.findByRole("alert")).toHaveTextContent("Connect an account first.");
  });

  it("loading: skeletons, and the switch is still there", () => {
    vi.mocked(ipc.learnGraduation).mockReturnValue(never());
    renderCard();
    expect(screen.getByTestId("graduation-loading")).toBeInTheDocument();
    expect(switchButton()).toBeEnabled();
  });

  it("error: Rust's message and Retry; the switch still works", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnGraduation).mockRejectedValueOnce({ kind: "internal", message: "No list." });
    renderCard();
    expect(await screen.findByRole("alert")).toHaveTextContent("No list.");
    expect(switchButton()).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByTestId("graduation-list")).toBeInTheDocument();
  });
});
