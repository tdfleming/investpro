// N1-08: Guided first run (UI_SPEC §10.2): no profile → `/welcome` once per run; the
// safety tour waits for it. Pro mode is untouched.
import { render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { InvestorProfile, ModeState, SessionState } from "../../lib/types";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { useFirstRunHoldsTour, useFirstRunRedirect, useFirstRunStore } from "./firstRun";

vi.mock("../../lib/ipc", () => ({ profileGet: vi.fn() }));

const GUIDED: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: ["plan_not_accepted", "check_not_passed"],
  epoch: 0,
};
const PRO: ModeState = {
  mode: "pro",
  money: "real",
  canTurnOnPro: true,
  proBlockers: [],
  epoch: 0,
};
const CONNECTED = { state: "connected" } as SessionState;

function Probe() {
  useFirstRunRedirect();
  const held = useFirstRunHoldsTour();
  return (
    <>
      <p data-testid="where">{useLocation().pathname}</p>
      <p data-testid="held">{String(held)}</p>
    </>
  );
}

function renderProbe() {
  return render(
    <MemoryRouter initialEntries={["/today"]}>
      <Probe />
    </MemoryRouter>,
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  useFirstRunStore.getState().reset();
  useModeStore.getState().reset();
  useSessionStore.getState().reset();
  useSessionStore.getState().setSession(CONNECTED);
});

describe("first run", () => {
  it("opens /welcome when Guided has no profile, then releases the tour once it's left", async () => {
    vi.mocked(ipc.profileGet).mockResolvedValue(null);
    useModeStore.getState().setState(GUIDED);
    renderProbe();
    expect(screen.getByTestId("held")).toHaveTextContent("true");
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/welcome"));
    expect(ipc.profileGet).toHaveBeenCalledTimes(1);
    expect(useFirstRunStore.getState().checked).toBe(true);
  });

  it("stays put with a saved profile", async () => {
    vi.mocked(ipc.profileGet).mockResolvedValue({} as InvestorProfile);
    useModeStore.getState().setState(GUIDED);
    renderProbe();
    await waitFor(() => expect(screen.getByTestId("held")).toHaveTextContent("false"));
    expect(screen.getByTestId("where")).toHaveTextContent("/today");
  });

  it("checks only once per run (skip doesn't loop back)", async () => {
    vi.mocked(ipc.profileGet).mockResolvedValue(null);
    useModeStore.getState().setState(GUIDED);
    useFirstRunStore.getState().setChecked();
    renderProbe();
    await Promise.resolve();
    expect(ipc.profileGet).not.toHaveBeenCalled();
    expect(screen.getByTestId("where")).toHaveTextContent("/today");
  });

  it("does nothing in Pro mode or before connecting", async () => {
    useModeStore.getState().setState(PRO);
    renderProbe();
    expect(screen.getByTestId("held")).toHaveTextContent("false");
    useModeStore.getState().setState(GUIDED);
    useSessionStore.getState().setSession({ state: "no_key" } as SessionState);
    await Promise.resolve();
    expect(ipc.profileGet).not.toHaveBeenCalled();
  });

  it("a failed read doesn't force the flow", async () => {
    vi.mocked(ipc.profileGet).mockRejectedValue({ kind: "internal", message: "x" });
    useModeStore.getState().setState(GUIDED);
    renderProbe();
    await waitFor(() => expect(screen.getByTestId("held")).toHaveTextContent("false"));
    expect(screen.getByTestId("where")).toHaveTextContent("/today");
  });

  it("holds the tour while the welcome flow is on screen", () => {
    useModeStore.getState().setState(GUIDED);
    useFirstRunStore.getState().setChecked();
    useFirstRunStore.getState().setInWelcome(true);
    vi.mocked(ipc.profileGet).mockResolvedValue(null);
    renderProbe();
    expect(screen.getByTestId("held")).toHaveTextContent("true");
  });
});
