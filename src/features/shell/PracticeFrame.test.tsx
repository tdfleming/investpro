// N2-03: the PRACTICE badge and practice frame show while money is practice, and the live
// toggle is hidden then (UI_SPEC §10.1).
import { act, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ModeState } from "../../lib/types";
import { PRO_MODE_STATE } from "../../test/modeState";
import { ContentFrame } from "./ModeChips";
import { useModeStore } from "./modeStore";
import { TopBar } from "./TopBar";

// The top bar's other parts have their own tests; stub them so only the money UI is tested.
vi.mock("./LiveToggle", () => ({ LiveToggle: () => <button type="button">Live trading</button> }));
vi.mock("./AccountPicker", () => ({ AccountPicker: () => null }));
vi.mock("./MarketStatus", () => ({ MarketStatus: () => null }));
vi.mock("../market/SearchBox", () => ({ SearchBox: () => null }));
vi.mock("../orders/CancelAllButton", () => ({ CancelAllButton: () => null }));

const GUIDED_PRACTICE: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: ["plan_not_accepted", "check_not_passed"],
  epoch: 0,
};
const GUIDED_REAL: ModeState = { ...GUIDED_PRACTICE, money: "real" };

const BADGE = { name: "Practice money: nothing is sent to ClearStreet" };

function renderShellParts() {
  return render(
    <MemoryRouter initialEntries={["/today"]}>
      <TopBar />
      <ContentFrame>
        <h1>Page</h1>
      </ContentFrame>
    </MemoryRouter>,
  );
}

const main = () => screen.getByRole("main");
const liveToggle = () => screen.queryByRole("button", { name: "Live trading" });

beforeEach(() => {
  useModeStore.getState().reset();
});

describe("practice money in the shell (UI_SPEC §10.1)", () => {
  it("practice: PRACTICE badge in the top bar, practice frame, no live toggle", () => {
    useModeStore.getState().setState(GUIDED_PRACTICE);
    renderShellParts();
    expect(screen.getByRole("img", BADGE)).toHaveTextContent("PRACTICE");
    expect(liveToggle()).not.toBeInTheDocument();
    expect(screen.queryByText("REAL MONEY")).not.toBeInTheDocument();
    expect(main()).toHaveAttribute("data-practice-frame");
    expect(main().className).toContain("border-t-2 border-practice-line");
  });

  it.each<[string, ModeState]>([
    ["Guided real", GUIDED_REAL],
    ["Pro", PRO_MODE_STATE],
  ])("%s: no badge, no frame, live toggle shown", (_, state) => {
    useModeStore.getState().setState(state);
    renderShellParts();
    expect(screen.queryByRole("img", BADGE)).not.toBeInTheDocument();
    expect(liveToggle()).toBeInTheDocument();
    expect(main()).not.toHaveAttribute("data-practice-frame");
    expect(main().className).not.toContain("practice");
  });

  it("unknown mode (before mode_get): no badge, no frame, live toggle as in 0.1.2", () => {
    renderShellParts();
    expect(screen.queryByRole("img", BADGE)).not.toBeInTheDocument();
    expect(liveToggle()).toBeInTheDocument();
    expect(main()).not.toHaveAttribute("data-practice-frame");
  });

  it("follows mode-changed money switches both ways", () => {
    useModeStore.getState().setState(GUIDED_REAL);
    renderShellParts();
    expect(screen.getByText("REAL MONEY")).toBeInTheDocument();

    act(() => useModeStore.getState().setState({ ...GUIDED_PRACTICE, epoch: 1 }));
    expect(screen.getByRole("img", BADGE)).toBeInTheDocument();
    expect(liveToggle()).not.toBeInTheDocument();
    expect(main()).toHaveAttribute("data-practice-frame");

    act(() => useModeStore.getState().setState({ ...GUIDED_REAL, epoch: 2 }));
    expect(screen.queryByRole("img", BADGE)).not.toBeInTheDocument();
    expect(liveToggle()).toBeInTheDocument();
    expect(main()).not.toHaveAttribute("data-practice-frame");
  });
});
