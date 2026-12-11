// N5-02: Today's brief (UI_SPEC §10.3 item 2). It costs the user money, so it is asked for only
// by a button; its events never mix with the chat's; nothing carries over to another account,
// kind of money or mode.
import { QueryClientProvider, focusManager } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useAnnounceStore } from "../../lib/announce";
import { fmtTime } from "../../lib/format";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { CoachStatus, DailyBriefResult, SessionState } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { clearCoachOnSessionChange, useCoachStore } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { useCoachResponses } from "../coach/queries";
import {
  GUIDED_PRACTICE,
  GUIDED_REAL,
  ON,
  TEXT_CHANGED,
  answer,
  appError,
  briefEvent,
  deferred,
  event,
} from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { BriefCard } from "./BriefCard";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: Listener) => {
    listeners.set(name, cb);
    return Promise.resolve(() => listeners.delete(name));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachDailyBrief: vi.fn(),
  coachCancel: vi.fn(),
  coachFeedback: vi.fn(),
}));

function Where() {
  const { pathname, hash, state } = useLocation();
  const from = (state as { from?: string } | null)?.from ?? "";
  return <p data-testid="where">{`${pathname}${hash} ${from}`}</p>;
}

function App({ today = true }: { today?: boolean }) {
  useCoachResponses();
  return (
    <>
      {today && <BriefCard />}
      <Where />
    </>
  );
}

function renderCard(status: CoachStatus = ON) {
  vi.mocked(ipc.coachStatus).mockResolvedValue(status);
  const client = createQueryClient();
  const ui = (today: boolean) => (
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/today"]}>
        <App today={today} />
      </MemoryRouter>
    </QueryClientProvider>
  );
  const view = render(ui(true));
  return { client, show: (today: boolean) => view.rerender(ui(today)) };
}

const emit = (payload: unknown, name = "coach-response") =>
  act(async () => listeners.get(name)?.({ payload }));
const now = new Date().toISOString();
const brief = (text: string, asOf = now) => answer({ route: "daily_brief", text, asOf });
const card = () => screen.getByTestId("brief");
const get = () => screen.findByRole("button", { name: "Get today's brief" });
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 20)));

beforeEach(() => {
  vi.resetAllMocks();
  listeners.clear();
  vi.mocked(ipc.coachDailyBrief).mockResolvedValue({ requestId: "b1" });
  vi.mocked(ipc.coachCancel).mockResolvedValue(undefined);
  useCoachStore.getState().clearConversation();
  useAnnounceStore.setState({ message: "", seq: 0 });
  useModeStore.getState().reset();
  useModeStore.getState().setState(GUIDED_PRACTICE);
});

describe("Today's brief", () => {
  it("asks only on the button, streams plain text, then shows the checked answer", async () => {
    const user = userEvent.setup();
    const { client } = renderCard();
    const button = await get();
    expect(card()).toHaveTextContent(COACH_COPY.disclaimer);
    await act(() => client.invalidateQueries());
    await settle();
    expect(ipc.coachDailyBrief).not.toHaveBeenCalled();

    await user.click(button);
    expect(ipc.coachDailyBrief).toHaveBeenCalledExactlyOnceWith();
    expect(screen.queryByRole("button", { name: "Get today's brief" })).not.toBeInTheDocument();
    await emit(briefEvent("b1", "tool", { toolLabel: "news" }));
    expect(screen.getByText("Looking up news…")).toBeInTheDocument();
    await emit(briefEvent("b1", "streaming", { textDelta: "A **quiet** " }));
    await emit(briefEvent("b1", "streaming", { textDelta: "day." }));
    expect(card()).toHaveTextContent("A **quiet** day.");
    expect(useAnnounceStore.getState().seq).toBe(0);

    await emit(briefEvent("b1", "done", { answer: brief("A **quiet** day [[c:c1]].") }));
    expect(card().querySelector("strong")).toHaveTextContent("quiet");
    expect(card()).toHaveTextContent(
      `Prepared ${fmtTime(now).slice(0, 5)} · from your holdings, news and events`,
    );
    expect(screen.getByRole("list", { name: "Sources" })).toBeInTheDocument();
    expect(card()).toHaveTextContent(COACH_COPY.disclaimer);
    expect(useAnnounceStore.getState().message).toBe(COACH_COPY.briefReady);
    expect(unnamedControls(card())).toEqual([]);
  });

  it("a stored brief shows at once; focus and coming back don't ask again", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachDailyBrief).mockResolvedValue({ cached: brief("Stored.") });
    const { client, show } = renderCard();
    await user.click(await get());
    expect(await screen.findByText("Stored.")).toBeInTheDocument();
    show(false);
    show(true);
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    focusManager.setFocused(undefined);
    await act(() => client.invalidateQueries());
    await settle();
    expect(screen.getByText("Stored.")).toBeInTheDocument();
    expect(ipc.coachDailyBrief).toHaveBeenCalledTimes(1);
  });

  it("keeps arriving while the user is on another screen", async () => {
    const user = userEvent.setup();
    const { show } = renderCard();
    await user.click(await get());
    show(false);
    await emit(briefEvent("b1", "streaming", { textDelta: "Half." }));
    show(true);
    expect(card()).toHaveTextContent("Half.");
    expect(ipc.coachCancel).not.toHaveBeenCalled();
    await emit(briefEvent("b1", "done", { answer: brief("Whole.") }));
    expect(card()).toHaveTextContent("Whole.");
  });

  it("takes only its own events, early ones too", async () => {
    const user = userEvent.setup();
    const started = deferred<DailyBriefResult>();
    vi.mocked(ipc.coachDailyBrief).mockReturnValue(started.promise);
    renderCard();
    await user.click(await get());
    await emit(event("b1", "streaming", { textDelta: "Chat. " }));
    await emit(briefEvent("b0", "streaming", { textDelta: "Old. " }));
    await emit(briefEvent("b1", "streaming", { textDelta: "Mine." }));
    await act(async () => started.resolve({ requestId: "b1" }));
    await emit(event("b1", "streaming", { textDelta: "Chat again." }));
    expect(card()).toHaveTextContent("Mine.");
    expect(card()).not.toHaveTextContent(/Chat|Old/);
    expect(useCoachStore.getState().turns).toEqual([]);
  });

  it("Refresh asks again and keeps the old brief until the new one; a failure keeps it", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachDailyBrief).mockResolvedValueOnce({ cached: brief("Old one.") });
    renderCard();
    await user.click(await get());
    await user.click(await screen.findByRole("button", { name: "Refresh" }));
    expect(ipc.coachDailyBrief).toHaveBeenLastCalledWith(true);
    expect(card()).toHaveTextContent("Old one.");
    await emit(briefEvent("b1", "streaming", { textDelta: "New so far." }));
    expect(card()).not.toHaveTextContent("Old one.");
    await emit(briefEvent("b1", "error", { error: appError("api", "Coach is down.") }));
    expect(card()).toHaveTextContent("Old one.");
    expect(card()).toHaveTextContent("Coach is down.");

    vi.mocked(ipc.coachDailyBrief).mockResolvedValueOnce({ requestId: "b2" });
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    await emit(briefEvent("b2", "done", { answer: brief("New one.") }));
    expect(card()).toHaveTextContent("New one.");
    expect(card()).not.toHaveTextContent(/Old one|Coach is down/);
  });

  it("Stop cancels it, keeps what came, and the button is back", async () => {
    const user = userEvent.setup();
    renderCard();
    await user.click(await get());
    await emit(briefEvent("b1", "streaming", { textDelta: "Half." }));
    await user.click(screen.getByRole("button", { name: "Stop" }));
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("b1");
    expect(card()).toHaveTextContent("Half.");
    expect(card()).toHaveTextContent(COACH_COPY.stopped);
    expect(await get()).toBeInTheDocument();
  });

  it("the command failing shows Rust's message; asking again is up to the user", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachDailyBrief).mockRejectedValue(
      appError("not_connected", "Connect to ClearStreet first."),
    );
    renderCard();
    await user.click(await get());
    expect(await screen.findByText("Connect to ClearStreet first.")).toBeInTheDocument();
    await settle();
    expect(ipc.coachDailyBrief).toHaveBeenCalledTimes(1);
    expect(await get()).toBeEnabled();
  });

  it("a refusal shows its line and none of the text", async () => {
    const user = userEvent.setup();
    renderCard();
    await user.click(await get());
    await emit(briefEvent("b1", "streaming", { textDelta: "Well, " }));
    await emit(briefEvent("b1", "refused"));
    expect(card()).toHaveTextContent(COACH_COPY.refused);
    expect(card()).not.toHaveTextContent("Well,");
  });

  it("at the limit: says so, a stored brief still opens, and Refresh is off", async () => {
    const user = userEvent.setup();
    const limit = COACH_COPY.capReached("$10.00");
    vi.mocked(ipc.coachDailyBrief).mockRejectedValueOnce(appError("blocked", limit));
    renderCard({ ...ON, capReached: true });
    expect(await screen.findByText(limit)).toBeInTheDocument();
    await user.click(await get());
    expect(await screen.findByTestId("coach-problem")).toHaveTextContent(limit);
    expect(screen.getAllByText(limit)).toHaveLength(1);
    vi.mocked(ipc.coachDailyBrief).mockResolvedValueOnce({ cached: brief("Stored.") });
    await user.click(await get());
    expect(await screen.findByText("Stored.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Open Settings" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/settings#coach");
  });

  it("yesterday's brief isn't today's", async () => {
    const user = userEvent.setup();
    const old = new Date(Date.now() - 48 * 3_600_000).toISOString();
    vi.mocked(ipc.coachDailyBrief).mockResolvedValueOnce({ cached: brief("Old news.", old) });
    renderCard();
    await user.click(await get());
    await user.click(await get());
    expect(screen.queryByText("Old news.")).not.toBeInTheDocument();
    // Not a refresh: today's may be stored already.
    expect(ipc.coachDailyBrief).toHaveBeenLastCalledWith();
  });

  const session = (selectedAccountId: number): SessionState => ({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [1, 2],
    selectedAccountId,
  });
  it.each([
    ["the kind of money or the mode", () => emit({ ...GUIDED_REAL, epoch: 2 }, "mode-changed")],
    ["the account", () => act(async () => clearCoachOnSessionChange(session(1), session(2)))],
  ])("changing %s while it runs stops it and shows nothing of it", async (_, change) => {
    const user = userEvent.setup();
    renderCard();
    await user.click(await get());
    await emit(briefEvent("b1", "streaming", { textDelta: "Practice text." }));
    await change();
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("b1");
    await emit(briefEvent("b1", "done", { answer: brief("Practice brief.") }));
    expect(card()).not.toHaveTextContent(/Practice/);
    expect(await get()).toBeEnabled();
  });

  it("changed before the command replied: the unseen brief is cancelled, a stored one dropped", async () => {
    const user = userEvent.setup();
    const first = deferred<DailyBriefResult>();
    const second = deferred<DailyBriefResult>();
    vi.mocked(ipc.coachDailyBrief)
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise);
    renderCard();
    await user.click(await get());
    await emit({ ...GUIDED_REAL, epoch: 2 }, "mode-changed");
    await act(async () => first.resolve({ requestId: "b1" }));
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("b1");
    await user.click(await get());
    await emit({ ...GUIDED_PRACTICE, epoch: 3 }, "mode-changed");
    await act(async () => second.resolve({ cached: brief("Real brief.") }));
    expect(card()).not.toHaveTextContent("Real brief.");
  });

  it("new consent text: says so; the consent screen comes back to Today", async () => {
    const user = userEvent.setup();
    renderCard(TEXT_CHANGED);
    expect(await screen.findByText(COACH_COPY.textChanged)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Review what's sent" }));
    await waitFor(() =>
      expect(screen.getByTestId("where")).toHaveTextContent("/coach/consent /today"),
    );
  });
});
