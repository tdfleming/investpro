// N4-04: the coach dock in the real Shell (UI_SPEC §10.9): streaming, early and late events,
// Stop, clearing, the not-set-up and over-limit states, the Omni tab, "Ask the coach about
// this", and Pro mode keeping today's Omni dock.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Term } from "../../components";
import { useAnnounceStore } from "../../lib/announce";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { CoachResponseEvent, CoachStatus, ModeState } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useFeedbackStore } from "../omni/Feedback";
import { useOmniStore } from "../omni/omniStore";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { Shell } from "../shell/Shell";
import { clearCoachConversation, useCoachStore } from "./coachStore";
import { COACH_COPY } from "./copy";
import {
  GUIDED_PRACTICE,
  GUIDED_REAL,
  INST,
  NEW,
  ON,
  TEXT_CHANGED,
  answer,
  appError,
  briefEvent,
  deferred,
  event,
} from "./testUtils";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Set<Listener>>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: Listener) => {
    const set = listeners.get(name) ?? new Set();
    set.add(cb);
    listeners.set(name, set);
    return Promise.resolve(() => set.delete(cb));
  }),
}));

// Everything else the Shell reads stays pending.
vi.mock("../../lib/ipc", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../lib/ipc")>();
  return Object.fromEntries(
    Object.entries(actual).map(([name, value]) => [
      name,
      typeof value === "function" ? vi.fn(() => new Promise(() => {})) : value,
    ]),
  );
});

const PRO: ModeState = { ...GUIDED_REAL, mode: "pro", canTurnOnPro: true };

function Where() {
  const loc = useLocation();
  return <p data-testid="where">{loc.pathname + loc.hash}</p>;
}

function renderShell(path = "/today") {
  const client = createQueryClient();
  const view = render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route element={<Shell />}>
            <Route
              path="*"
              element={
                <>
                  <Where />
                  <Term termId="pe-ratio" />
                </>
              }
            />
          </Route>
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { ...view, client };
}

async function emit(payload: CoachResponseEvent | ModeState, name = "coach-response") {
  await waitFor(() => expect(listeners.get(name)?.size).toBeGreaterThan(0));
  await act(async () => {
    for (const cb of [...(listeners.get(name) ?? [])]) cb({ payload });
    await Promise.resolve();
  });
}

const box = () => screen.findByRole("textbox", { name: COACH_COPY.composer });
const turns = () => screen.getAllByTestId("coach-turn");

async function send(user: ReturnType<typeof userEvent.setup>, text: string) {
  await user.type(await box(), `${text}{Enter}`);
}

function openDock(status: CoachStatus = ON, mode: ModeState = GUIDED_PRACTICE) {
  vi.mocked(ipc.coachStatus).mockResolvedValue(status);
  useModeStore.getState().setState(mode);
  useOmniStore.getState().setOpen(true);
}

beforeEach(() => {
  listeners.clear();
  vi.clearAllMocks();
  vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: false });
  vi.mocked(ipc.coachAsk)
    .mockReset()
    .mockResolvedValue({ requestId: "r1", conversationId: "conv-1" });
  vi.mocked(ipc.coachCancel).mockReset().mockResolvedValue(undefined);
  vi.mocked(ipc.coachExplainTerm).mockReset();
  vi.mocked(ipc.coachFeedback).mockReset().mockResolvedValue(undefined);
  vi.mocked(ipc.learnGlossary).mockResolvedValue([
    { id: "pe-ratio", term: "P/E ratio", short: "Price compared with profit.", long: "" },
  ]);
  useModeStore.getState().reset();
  useOmniStore.getState().reset();
  useFeedbackStore.setState({ sent: {} });
  useCoachStore.getState().clearConversation();
  useCoachStore.setState({ tab: "coach", focusSeq: 0 });
  useAnnounceStore.setState({ message: "", seq: 0 });
  useSessionStore.setState({
    session: {
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [1],
      selectedAccountId: 1,
    },
  });
});

describe("dock in Guided mode", () => {
  it.each([
    ["practice", GUIDED_PRACTICE],
    ["real", GUIDED_REAL],
  ])("opens with the top-bar button and ⌘J, with %s money", async (_, mode) => {
    const user = userEvent.setup();
    openDock(ON, mode);
    useOmniStore.getState().setOpen(false);
    renderShell();
    const button = screen.getByRole("button", { name: "Open the coach" });
    expect(screen.queryByRole("button", { name: "Open Omni AI" })).not.toBeInTheDocument();
    await user.click(button);
    expect(await box()).toHaveFocus();
    expect(screen.getByTestId("coach-dock")).toHaveStyle({ width: "460px" });
    expect(screen.getByText("This month: $3.42 of $10.00")).toBeInTheDocument();
    expect(unnamedControls(screen.getByTestId("coach-dock"))).toEqual([]);
    await user.keyboard("{Meta>}j{/Meta}");
    expect(screen.queryByTestId("coach-dock")).not.toBeInTheDocument();
    expect(button).toHaveFocus();
    await user.keyboard("{Control>}j{/Control}");
    await box();
    await user.keyboard("{Escape}");
    expect(screen.queryByTestId("coach-dock")).not.toBeInTheDocument();
  });

  it("resizes with the keyboard and saves the shared width", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    screen.getByRole("separator", { name: "Resize coach panel" }).focus();
    await user.keyboard("{ArrowLeft}");
    expect(ipc.updateSettings).toHaveBeenCalledWith({ omniDockWidth: 480 });
  });

  it("not set up: the pitch and a button to the consent screen; no chat", async () => {
    const user = userEvent.setup();
    openDock(NEW);
    renderShell("/journal");
    expect(await screen.findByText(COACH_COPY.notSetUp)).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: COACH_COPY.composer })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Set up the coach" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/coach/consent");
  });

  it("new consent text: says so, and the consent screen comes back here", async () => {
    const user = userEvent.setup();
    openDock(TEXT_CHANGED);
    renderShell("/journal");
    expect(
      await screen.findByText("The consent text changed. Please review it again."),
    ).toBeInTheDocument();
    expect(screen.queryByText(COACH_COPY.notSetUp)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Set up the coach" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Review what's sent" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/coach/consent");
  });

  it("says the coach is fake in the mock build only", async () => {
    openDock();
    const first = renderShell();
    expect(await screen.findByText(COACH_COPY.fakeCoach)).toBeInTheDocument();
    first.unmount();
    openDock({ ...ON, build: "prod" });
    renderShell();
    await box();
    expect(screen.queryByText(COACH_COPY.fakeCoach)).not.toBeInTheDocument();
  });

  it("over the limit: says so, links to Settings, and nothing can be sent", async () => {
    const user = userEvent.setup();
    openDock({ ...ON, spent: "10.00", capReached: true });
    renderShell();
    const dock = await screen.findByTestId("coach-dock");
    expect(
      await within(dock).findByText(
        "You've reached this month's coach limit of $10.00. Change it in Settings.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: COACH_COPY.suggestions })).not.toBeInTheDocument();
    await send(user, "Hello");
    expect(ipc.coachAsk).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Open Settings" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/settings#coach");
  });

  it.each([
    ["7.99", false],
    ["8.00", true],
  ])("spend meter at %s: amber %s", async (spent, amber) => {
    openDock({ ...ON, spent });
    renderShell();
    const meter = await screen.findByText(`This month: $${spent} of $10.00`);
    expect(meter.classList.contains("text-live")).toBe(amber);
  });

  it("a failed status read shows Retry, not the set-up text", async () => {
    openDock();
    vi.mocked(ipc.coachStatus).mockRejectedValue(appError("internal", "Couldn't read it."));
    renderShell();
    const dock = await screen.findByTestId("coach-dock");
    expect(await within(dock).findByText("Couldn't read it.")).toBeInTheDocument();
    expect(within(dock).getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });
});

describe("asking", () => {
  it("streams plain text, shows lookups, then the checked answer", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "  Is **this** ok?");
    // Sent exactly as typed, with the screen.
    expect(ipc.coachAsk).toHaveBeenCalledWith({
      text: "  Is **this** ok?",
      context: { screen: "today" },
    });
    expect(screen.getByTestId("coach-question").textContent).toBe("  Is **this** ok?");

    await emit(event("r1", "tool", { toolLabel: "your holdings" }));
    expect(screen.getByText("Looking up your holdings…")).toBeInTheDocument();
    await emit(event("r1", "streaming", { textDelta: "One **two** <b>x</b>. " }));
    await emit(event("r1", "streaming", { textDelta: "[a](http://b.c) {{fig:w}}" }));
    const turn = turns()[0];
    expect(turn).toHaveTextContent("One **two** <b>x</b>. [a](http://b.c) {{fig:w}}");
    expect(turn.querySelector("strong, b, a")).toBeNull();
    expect(turn).toHaveAttribute("aria-busy", "true");
    expect(screen.queryByText(/Looking up/)).not.toBeInTheDocument();
    // Nothing is read out while it streams.
    expect(screen.getByRole("log")).toHaveAttribute("aria-live", "off");
    expect(useAnnounceStore.getState().seq).toBe(0);

    const before = vi.mocked(ipc.coachStatus).mock.calls.length;
    await emit(event("r1", "done", { answer: answer() }));
    expect(turn).not.toHaveTextContent("One **two**");
    expect(turn.querySelector("strong")).toHaveTextContent("+4.20%");
    expect(
      within(within(turn).getByRole("list", { name: "Sources" })).getByText(
        "Holdings · 2026-12-10",
      ),
    ).toBeInTheDocument();
    expect(within(turn).getByText(COACH_COPY.disclaimer)).toBeInTheDocument();
    expect(within(turn).queryByText(/Answered by/)).not.toBeInTheDocument();
    expect(turn).toHaveAttribute("aria-busy", "false");
    expect(useAnnounceStore.getState()).toMatchObject({ seq: 1, message: "The coach answered." });
    // The spend meter is read again.
    await waitFor(() =>
      expect(vi.mocked(ipc.coachStatus).mock.calls.length).toBeGreaterThan(before),
    );
    expect(unnamedControls(screen.getByTestId("coach-dock"))).toEqual([]);
  });

  it("buffers events that arrive before coach_ask replies, and never mixes requests", async () => {
    const user = userEvent.setup();
    const started = deferred<{ requestId: string; conversationId: string }>();
    vi.mocked(ipc.coachAsk).mockReturnValueOnce(started.promise);
    openDock();
    renderShell();
    await send(user, "Hi");
    await emit(event("other", "streaming", { textDelta: "Not mine." }));
    await emit(event("r1", "streaming", { textDelta: "First. " }));
    await emit(event("r1", "streaming", { textDelta: "Second." }));
    expect(turns()[0]).not.toHaveTextContent("First.");
    await act(async () => started.resolve({ requestId: "r1", conversationId: "conv-1" }));
    expect(turns()[0]).toHaveTextContent("First. Second.");
    expect(turns()[0]).not.toHaveTextContent("Not mine.");
    await emit(event("other", "done", { answer: answer({ text: "Not mine either." }) }));
    expect(turns()[0]).not.toHaveTextContent("Not mine either.");
    expect(useCoachStore.getState().turns[0].early).toEqual([]);
  });

  it("ignores the brief's events, also before coach_ask has replied", async () => {
    const user = userEvent.setup();
    const started = deferred<{ requestId: string; conversationId: string }>();
    vi.mocked(ipc.coachAsk).mockReturnValueOnce(started.promise);
    openDock();
    renderShell();
    await send(user, "Hi");
    await emit(briefEvent("r1", "streaming", { textDelta: "Brief text." }));
    await act(async () => started.resolve({ requestId: "r1", conversationId: "conv-1" }));
    await emit(briefEvent("r1", "done", { answer: answer({ text: "A whole brief." }) }));
    expect(turns()).toHaveLength(1);
    expect(turns()[0]).not.toHaveTextContent(/brief/i);
    expect(turns()[0]).toHaveAttribute("aria-busy", "true");
  });

  it("a whole answer can arrive before coach_ask replies", async () => {
    const user = userEvent.setup();
    const started = deferred<{ requestId: string; conversationId: string }>();
    vi.mocked(ipc.coachAsk).mockReturnValueOnce(started.promise);
    openDock();
    renderShell();
    await send(user, "Hi");
    await emit(event("r1", "done", { answer: answer({ text: "Quick answer." }) }));
    await act(async () => started.resolve({ requestId: "r1", conversationId: "conv-1" }));
    expect(turns()[0]).toHaveTextContent("Quick answer.");
    expect(ipc.coachCancel).not.toHaveBeenCalled();
    expect(useAnnounceStore.getState().message).toBe("The coach answered.");
  });

  it("only one answer at a time; the next question continues the conversation", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await send(user, "Two");
    expect(ipc.coachAsk).toHaveBeenCalledTimes(1);
    await emit(event("r1", "done", { answer: answer() }));
    vi.mocked(ipc.coachAsk).mockResolvedValueOnce({ requestId: "r2", conversationId: "conv-1" });
    // "Two" is still in the box.
    await user.type(await box(), "{Enter}");
    expect(ipc.coachAsk).toHaveBeenLastCalledWith({
      conversationId: "conv-1",
      text: "Two",
      context: { screen: "today" },
    });
    // A late event for the finished answer changes nothing.
    await emit(event("r1", "streaming", { textDelta: "Late." }));
    await emit(event("r1", "error", { error: appError("internal", "Late error.") }));
    expect(screen.queryByText(/Late/)).not.toBeInTheDocument();
  });

  it("suggested questions follow the screen and send with its instrument", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell(`/instrument/${INST}`);
    const list = await screen.findByRole("list", { name: COACH_COPY.suggestions });
    expect(within(list).getAllByRole("button")).toHaveLength(3);
    await user.click(within(list).getByRole("button", { name: "What does this company do?" }));
    expect(ipc.coachAsk).toHaveBeenCalledWith({
      text: "What does this company do?",
      context: { screen: "instrument", instrumentId: INST },
    });
    expect(await box()).toHaveFocus();
    expect(screen.queryByRole("list", { name: COACH_COPY.suggestions })).not.toBeInTheDocument();
  });

  it("refuses a question over 4,000 characters without cutting it", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await user.click(await box());
    await user.paste("é".repeat(4001));
    expect(screen.getByRole("alert")).toHaveTextContent(COACH_COPY.tooLong);
    await user.keyboard("{Enter}");
    expect(ipc.coachAsk).not.toHaveBeenCalled();
    await user.keyboard("{Backspace}{Enter}");
    expect(ipc.coachAsk).toHaveBeenCalledTimes(1);
  });

  it('"Answered by" only after a fallback, not for a dated id of the same model', async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(event("r1", "done", { answer: answer({ servedBy: "claude-opus-5-5-20260901" }) }));
    expect(screen.queryByText(/Answered by/)).not.toBeInTheDocument();
    vi.mocked(ipc.coachAsk).mockResolvedValueOnce({ requestId: "r2", conversationId: "conv-1" });
    await send(user, "Two");
    await emit(event("r2", "done", { answer: answer({ servedBy: "claude-opus-4-8" }) }));
    expect(screen.getByText("Answered by Claude Opus 4.8")).toBeInTheDocument();
  });

  it("thumbs save feedback with coach_feedback, once", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(event("r1", "done", { answer: answer() }));
    await user.click(screen.getByRole("button", { name: "Not helpful" }));
    expect(screen.getByText("Saved on this computer only.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Send feedback" }));
    expect(ipc.coachFeedback).toHaveBeenCalledExactlyOnceWith("answer-1", "down", undefined);
    expect(await screen.findByText("Thanks for the feedback")).toBeInTheDocument();
    expect(ipc.omniFeedback).not.toHaveBeenCalled();
  });
});

describe("failures", () => {
  it("a refusal drops what had streamed", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(event("r1", "streaming", { textDelta: "Well, " }));
    await emit(event("r1", "refused"));
    expect(turns()[0]).toHaveTextContent("The coach can't help with that one.");
    expect(turns()[0]).not.toHaveTextContent("Well,");
    expect(useAnnounceStore.getState().message).toBe(COACH_COPY.refused);
  });

  it("an error shows Rust's message; without one, the unavailable line", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(
      event("r1", "error", {
        error: appError("api", "The coach's answer was cut off. Try a shorter question."),
      }),
    );
    expect(screen.getByTestId("coach-problem")).toHaveTextContent(
      "The coach's answer was cut off.",
    );
    vi.mocked(ipc.coachAsk).mockResolvedValueOnce({ requestId: "r2", conversationId: "conv-1" });
    await send(user, "Two");
    await emit(event("r2", "done"));
    expect(within(turns()[1]).getByTestId("coach-problem")).toHaveTextContent(
      "Coach unavailable. Try again in a moment.",
    );
  });

  it("coach_ask itself failing shows the message, and the next question starts fresh", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(event("r1", "done", { answer: answer() }));
    vi.mocked(ipc.coachAsk).mockRejectedValueOnce(appError("validation", "Ask again."));
    await send(user, "Two");
    await waitFor(() => expect(turns()[1]).toHaveTextContent("Ask again."));
    await send(user, "Three");
    expect(ipc.coachAsk).toHaveBeenLastCalledWith({ text: "Three", context: { screen: "today" } });
  });
});

describe("Stop", () => {
  it("cancels, keeps the partial text, and says it still counts", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(event("r1", "streaming", { textDelta: "Half." }));
    await user.click(screen.getByRole("button", { name: "Stop" }));
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("r1");
    expect(turns()[0]).toHaveTextContent("Half.");
    expect(turns()[0]).toHaveTextContent(
      "Stopped. This answer still counts toward your monthly limit.",
    );
    // A late answer for it is ignored.
    await emit(event("r1", "done", { answer: answer({ text: "Too late." }) }));
    expect(screen.queryByText("Too late.")).not.toBeInTheDocument();
  });

  it("works before the request id is known", async () => {
    const user = userEvent.setup();
    const started = deferred<{ requestId: string; conversationId: string }>();
    vi.mocked(ipc.coachAsk).mockReturnValueOnce(started.promise);
    openDock();
    renderShell();
    await send(user, "One");
    await user.click(screen.getByRole("button", { name: "Stop" }));
    expect(ipc.coachCancel).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Stopping…" })).toBeDisabled();
    await act(async () => started.resolve({ requestId: "r1", conversationId: "conv-1" }));
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("r1");
    await waitFor(() => expect(turns()[0]).toHaveTextContent(COACH_COPY.stopped));
  });

  it("shows an error when it can't be stopped, and can be pressed again", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachCancel).mockRejectedValueOnce(appError("internal", "Couldn't stop."));
    openDock();
    renderShell();
    await send(user, "One");
    await user.click(screen.getByRole("button", { name: "Stop" }));
    expect(await screen.findByText("Couldn't stop.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
  });
});

describe("clearing", () => {
  it("a money change clears the dock and ignores the old request", async () => {
    const user = userEvent.setup();
    openDock();
    renderShell();
    await send(user, "One");
    await emit(event("r1", "streaming", { textDelta: "Practice text." }));
    await emit({ ...GUIDED_REAL, epoch: 2 }, "mode-changed");
    expect(screen.queryByTestId("coach-turn")).not.toBeInTheDocument();
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("r1");
    await emit(event("r1", "done", { answer: answer({ text: "Old answer." }) }));
    expect(screen.queryByText("Old answer.")).not.toBeInTheDocument();
    vi.mocked(ipc.coachAsk).mockResolvedValueOnce({ requestId: "r2", conversationId: "conv-2" });
    await send(user, "New");
    expect(ipc.coachAsk).toHaveBeenLastCalledWith({ text: "New", context: { screen: "today" } });
  });

  it("cleared while coach_ask was starting: the unseen answer is cancelled", async () => {
    const user = userEvent.setup();
    const started = deferred<{ requestId: string; conversationId: string }>();
    vi.mocked(ipc.coachAsk).mockReturnValueOnce(started.promise);
    openDock();
    renderShell();
    await send(user, "One");
    act(clearCoachConversation);
    await act(async () => started.resolve({ requestId: "r1", conversationId: "conv-1" }));
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("r1");
    expect(useCoachStore.getState()).toMatchObject({ turns: [], conversationId: null });
  });
});

describe('"Ask the coach about this"', () => {
  it("is there only while the coach is on", async () => {
    openDock(NEW);
    renderShell();
    await screen.findByText("P/E ratio");
    await screen.findByText(COACH_COPY.notSetUp);
    expect(screen.queryByText("Ask the coach about this")).not.toBeInTheDocument();
  });

  it("opens the dock with the answer; a follow-up question carries the term", async () => {
    const user = userEvent.setup();
    const explained = deferred<ReturnType<typeof answer>>();
    vi.mocked(ipc.coachExplainTerm).mockReturnValueOnce(explained.promise);
    openDock();
    useOmniStore.getState().setOpen(false);
    renderShell(`/instrument/${INST}`);
    await user.tab(); // reach the page, then the term by focus
    await act(async () => (await screen.findByText("P/E ratio")).focus());
    await user.click(await screen.findByRole("button", { name: "Ask the coach about this" }));
    expect(ipc.coachExplainTerm).toHaveBeenCalledExactlyOnceWith("pe-ratio", {
      screen: "instrument",
      instrumentId: INST,
      termId: "pe-ratio",
    });
    expect(await box()).toHaveFocus();
    expect(screen.getByTestId("coach-question")).toHaveTextContent('What does "P/E ratio" mean?');
    expect(screen.queryByRole("button", { name: "Stop" })).not.toBeInTheDocument();
    await act(async () => explained.resolve(answer({ text: "It compares price and profit." })));
    expect(turns()[0]).toHaveTextContent("It compares price and profit.");

    await send(user, "Say more");
    expect(ipc.coachAsk).toHaveBeenCalledWith({
      text: "Say more",
      context: { screen: "instrument", instrumentId: INST, termId: "pe-ratio" },
    });
  });

  it("shows a failure in the dock", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachExplainTerm).mockRejectedValueOnce(
      appError("api", "Coach unavailable. Try again in a moment."),
    );
    openDock();
    renderShell();
    await act(async () => (await screen.findByText("P/E ratio")).focus());
    await user.click(await screen.findByRole("button", { name: "Ask the coach about this" }));
    expect(await screen.findByTestId("coach-problem")).toHaveTextContent("Coach unavailable.");
  });
});

describe("Omni", () => {
  it("Guided: a tab when Omni is on for the account, reachable by arrow keys", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: true });
    vi.mocked(ipc.omniListThreads).mockResolvedValue([]);
    openDock();
    renderShell();
    const coachTab = await screen.findByRole("tab", { name: "Coach" });
    expect(coachTab).toHaveAttribute("aria-selected", "true");
    act(() => coachTab.focus());
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Ask ClearStreet Omni" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(await screen.findByRole("textbox", { name: "Message Omni" })).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Coach" }));
    expect(await box()).toBeInTheDocument();
  });

  it("Guided: no tabs when it isn't, but Omni's consent screen still opens", async () => {
    vi.mocked(ipc.omniAgreements).mockResolvedValue([]);
    openDock();
    renderShell();
    await box();
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    act(() => useOmniStore.getState().showConsent());
    expect(await screen.findByText("Let Omni read your account data")).toBeInTheDocument();
    await userEvent.setup().click(screen.getByRole("button", { name: "Not now" }));
    expect(await box()).toBeInTheDocument();
  });

  it("Pro: today's Omni dock, no coach anywhere, and the coach is never asked for", async () => {
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: true });
    vi.mocked(ipc.omniListThreads).mockResolvedValue([]);
    openDock(ON, PRO);
    renderShell("/portfolio");
    expect(screen.getByRole("button", { name: "Open Omni AI" })).toHaveAttribute(
      "aria-controls",
      "omni-dock",
    );
    const dock = screen.getByTestId("omni-dock");
    expect(within(dock).getByRole("heading", { name: "Omni" })).toBeInTheDocument();
    expect(await screen.findByPlaceholderText("Ask Omni…")).toBeInTheDocument();
    expect(screen.getByText("AI responses can be wrong. Not investment advice.")).toBeVisible();
    expect(screen.queryByTestId("coach-dock")).not.toBeInTheDocument();
    expect(screen.queryByText("Ask the coach about this")).not.toBeInTheDocument();
    expect(ipc.coachStatus).not.toHaveBeenCalled();
  });
});
