// N1-07: Pro mode check (UI_SPEC §10.11). Questions and marking come from Rust.
import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { ModeState, ProCheckQuestions } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useModeStore } from "../shell/modeStore";
import { ProCheck } from "./ProCheck";

vi.mock("../../lib/ipc", () => ({
  modeGet: vi.fn(),
  modeProCheckQuestions: vi.fn(),
  modeProCheckSubmit: vi.fn(),
}));

const QUESTIONS: ProCheckQuestions = {
  questions: [
    {
      id: "limit",
      text: "A limit order to buy at $50…",
      options: [
        { id: "a", text: "fills at $50 or less" },
        { id: "b", text: "fills at any price" },
      ],
    },
    {
      id: "short",
      text: "Selling short means…",
      options: [
        { id: "a", text: "selling shares you borrowed" },
        { id: "b", text: "selling quickly" },
      ],
    },
  ],
};

function renderCheck() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={["/settings/pro-check"]}>
        <ProCheck />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  useModeStore.getState().reset();
  vi.mocked(ipc.modeProCheckQuestions).mockResolvedValue(QUESTIONS);
});

describe("ProCheck", () => {
  it("shows the title, lead and Rust's questions as labelled radio groups", async () => {
    renderCheck();
    expect(screen.getByRole("heading", { name: "Pro mode check" })).toBeInTheDocument();
    expect(
      screen.getByText(
        "Pro mode has every order type and no Guided limits. Answer these to turn it on.",
      ),
    ).toBeInTheDocument();
    const group = await screen.findByRole("group", { name: "1. A limit order to buy at $50…" });
    expect(within(group).getAllByRole("radio")).toHaveLength(2);
    expect(within(group).getByRole("radio", { name: "fills at $50 or less" })).not.toBeChecked();
    expect(screen.getByRole("group", { name: "2. Selling short means…" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Back to Settings" })).toHaveAttribute(
      "href",
      "/settings#mode",
    );
    expect(unnamedControls()).toEqual([]);
  });

  it("marks the wrong answers and allows a retry; a pass refreshes the mode", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeProCheckSubmit).mockResolvedValueOnce({ passed: false, wrong: ["short"] });
    renderCheck();
    await user.click(await screen.findByRole("radio", { name: "fills at $50 or less" }));
    await user.click(screen.getByRole("radio", { name: "selling quickly" }));
    await user.click(screen.getByRole("button", { name: "Check my answers" }));

    expect(ipc.modeProCheckSubmit).toHaveBeenCalledWith({ limit: "a", short: "b" });
    expect(await screen.findByText("1 answer needs another look.")).toBeInTheDocument();
    const short = screen.getByRole("group", { name: "2. Selling short means…" });
    expect(short).toHaveAttribute("aria-invalid", "true");
    expect(short).toHaveAccessibleDescription("Needs another look.");
    expect(
      screen.getByRole("group", { name: "1. A limit order to buy at $50…" }),
    ).not.toHaveAttribute("aria-invalid");

    const passedState: ModeState = {
      mode: "guided",
      money: "practice",
      canTurnOnPro: true,
      proBlockers: [],
      epoch: 0,
    };
    vi.mocked(ipc.modeGet).mockResolvedValue(passedState);
    vi.mocked(ipc.modeProCheckSubmit).mockResolvedValueOnce({ passed: true, wrong: [] });
    await user.click(screen.getByRole("radio", { name: "selling shares you borrowed" }));
    await user.click(screen.getByRole("button", { name: "Check my answers" }));
    expect(await screen.findByText("All correct. You can turn on Pro mode.")).toBeInTheDocument();
    expect(short).not.toHaveAttribute("aria-invalid");
    expect(ipc.modeGet).toHaveBeenCalledTimes(1);
    expect(useModeStore.getState().state).toEqual(passedState);
  });

  it("counts several wrong answers", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.modeProCheckSubmit).mockResolvedValue({
      passed: false,
      wrong: ["limit", "short"],
    });
    renderCheck();
    await user.click(await screen.findByRole("button", { name: "Check my answers" }));
    expect(await screen.findByText("2 answers need another look.")).toBeInTheDocument();
  });

  it("shows an error state with Retry when the questions fail to load", async () => {
    vi.mocked(ipc.modeProCheckQuestions).mockRejectedValue({
      kind: "internal",
      message: "Something went wrong.",
    });
    renderCheck();
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });
});
