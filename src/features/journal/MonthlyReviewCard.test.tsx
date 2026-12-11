// N6-02: the Journal's "Monthly review" (UI_SPEC §10.8). It costs the user money, so only the
// button asks; a stored review shows at once, a new one streams like Today's brief; Stop, errors,
// the monthly limit and "coach off" behave the same; it covers only the money in use.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useAnnounceStore } from "../../lib/announce";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { CoachStatus, Instrument, JournalEntry, Money } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useCoachStore } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { useCoachResponses } from "../coach/queries";
import {
  GUIDED_PRACTICE,
  GUIDED_REAL,
  NEW,
  ON,
  answer,
  appError,
  briefEvent,
  event,
} from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { JOURNAL_COPY } from "./copy";
import { JournalPage } from "./JournalPage";
import { finishedMonths, monthName, newYorkMonth } from "./months";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: Listener) => {
    listeners.set(name, cb);
    return Promise.resolve(() => listeners.delete(name));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  journalList: vi.fn(),
  journalAdd: vi.fn(),
  journalUpdate: vi.fn(),
  getInstrument: vi.fn(),
  coachStatus: vi.fn(),
  coachMonthlyReview: vi.fn(),
  coachCancel: vi.fn(),
  coachFeedback: vi.fn(),
}));

const COPY = JOURNAL_COPY.review;

const entry = (id: string, money: Money, createdAt: string): JournalEntry => ({
  id,
  money,
  kind: "note",
  note: `Note ${id}`,
  facts: [],
  clientOrderIds: [],
  outcome: null,
  createdAt,
  updatedAt: createdAt,
});

// Mid-month in New York, so no time zone moves them across a month.
const ENTRIES = [
  entry("now", "practice", new Date().toISOString()),
  entry("nov", "practice", "2026-11-20T15:00:00Z"),
  entry("oct-2", "practice", "2026-10-21T15:00:00Z"),
  entry("oct-1", "practice", "2026-10-02T15:00:00Z"),
  entry("sep", "real", "2026-09-15T15:00:00Z"),
];

function App() {
  useCoachResponses();
  return <JournalPage />;
}

function renderPage(status: CoachStatus = ON) {
  vi.mocked(ipc.coachStatus).mockResolvedValue(status);
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/journal"]}>
        <App />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return client;
}

const emit = (payload: unknown, name = "coach-response") =>
  act(async () => listeners.get(name)?.({ payload }));
const reviewEvent = (...args: Parameters<typeof event>) =>
  event(args[0], args[1], { route: "monthly_review", ...args[2] });
const review = (text: string) =>
  answer({ route: "monthly_review", text, asOf: "2026-12-01T14:00:00Z" });
const card = () => screen.getByTestId("monthly-review");
const reviewNov = () => screen.findByRole("button", { name: "Review November 2026" });
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 20)));

beforeEach(() => {
  vi.resetAllMocks();
  listeners.clear();
  vi.mocked(ipc.journalList).mockResolvedValue({ items: ENTRIES });
  vi.mocked(ipc.getInstrument).mockResolvedValue({ id: "x", symbol: "X" } as Instrument);
  vi.mocked(ipc.coachMonthlyReview).mockResolvedValue({ requestId: "m1" });
  vi.mocked(ipc.coachCancel).mockResolvedValue(undefined);
  useCoachStore.getState().clearConversation();
  useAnnounceStore.setState({ message: "", seq: 0 });
  useModeStore.getState().reset();
  useModeStore.getState().setState(GUIDED_PRACTICE);
});

describe("finishedMonths", () => {
  it("lists New York months that are over, newest first, once each, for one kind of money", () => {
    const now = new Date("2026-12-11T12:00:00Z");
    expect(finishedMonths(ENTRIES, "practice", now)).toEqual(["2026-11", "2026-10"]);
    expect(finishedMonths(ENTRIES, "real", now)).toEqual(["2026-09"]);
    // 1 Dec 03:00 UTC is still November in New York.
    const edge = [entry("e", "practice", "2026-12-01T03:00:00Z")];
    expect(finishedMonths(edge, "practice", now)).toEqual(["2026-11"]);
    expect(newYorkMonth("not a date")).toBeNull();
    expect(monthName("2026-01")).toBe("January 2026");
  });
});

describe("Monthly review", () => {
  it("offers finished months of the money in use; nothing is asked without the button", async () => {
    const client = renderPage();
    const month = await within(card()).findByRole("combobox", { name: COPY.month });
    const options = within(month)
      .getAllByRole("option")
      .map((o) => o.textContent);
    expect(options).toEqual(["November 2026", "October 2026"]);
    expect(await reviewNov()).toBeEnabled();
    expect(card()).toHaveTextContent(COACH_COPY.disclaimer);
    await act(() => client.invalidateQueries());
    await settle();
    expect(ipc.coachMonthlyReview).not.toHaveBeenCalled();
    expect(unnamedControls(card())).toEqual([]);

    await userEvent.setup().selectOptions(month, "2026-10");
    expect(screen.getByRole("button", { name: "Review October 2026" })).toBeInTheDocument();
    expect(ipc.coachMonthlyReview).not.toHaveBeenCalled();
  });

  it("a stored review shows at once; another month hides it; Refresh asks again", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachMonthlyReview).mockResolvedValueOnce({
      cached: review("**Steady** habits."),
    });
    renderPage();
    await user.click(await reviewNov());
    expect(ipc.coachMonthlyReview).toHaveBeenCalledExactlyOnceWith("2026-11");
    expect(await within(card()).findByText("Steady")).toBeInTheDocument();
    expect(card()).toHaveTextContent("Review of November 2026 · prepared Dec 1, 2026");
    expect(card()).toHaveTextContent(COACH_COPY.disclaimer);
    expect(useAnnounceStore.getState().message).toBe(COACH_COPY.reviewReady);

    const month = screen.getByRole("combobox", { name: COPY.month });
    await user.selectOptions(month, "2026-10");
    expect(card()).not.toHaveTextContent("habits");
    await user.selectOptions(month, "2026-11");
    expect(card()).toHaveTextContent("habits");

    await user.click(screen.getByRole("button", { name: COACH_COPY.refresh }));
    expect(ipc.coachMonthlyReview).toHaveBeenLastCalledWith("2026-11", true);
    expect(ipc.coachMonthlyReview).toHaveBeenCalledTimes(2);
  });

  it("streams plain text from its own events, then shows the checked answer", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await reviewNov());
    expect(screen.queryByRole("button", { name: /^Review / })).not.toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: COPY.month })).toBeDisabled();
    await emit(reviewEvent("m1", "tool", { toolLabel: "your journal" }));
    expect(card()).toHaveTextContent("Looking up your journal…");
    await emit(reviewEvent("m1", "streaming", { textDelta: "3 of 4 **sells** " }));
    await emit(briefEvent("m1", "streaming", { textDelta: "Brief text." }));
    await emit(event("m1", "streaming", { textDelta: "Chat text." }));
    await emit(reviewEvent("m1", "streaming", { textDelta: "were on down days." }));
    expect(card()).toHaveTextContent("3 of 4 **sells** were on down days.");
    expect(card()).not.toHaveTextContent(/Brief text|Chat text/);
    expect(useAnnounceStore.getState().seq).toBe(0);

    await emit(
      reviewEvent("m1", "done", { answer: review("3 of 4 **sells** were on down days.") }),
    );
    expect(card().querySelector("strong")).toHaveTextContent("sells");
    expect(card()).toHaveTextContent(COACH_COPY.disclaimer);
    expect(useAnnounceStore.getState().message).toBe(COACH_COPY.reviewReady);
    expect(screen.getByRole("button", { name: COACH_COPY.refresh })).toBeEnabled();
  });

  it("Stop cancels it, keeps what came, and the button is back", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await reviewNov());
    await emit(reviewEvent("m1", "streaming", { textDelta: "Half." }));
    await user.click(screen.getByRole("button", { name: COACH_COPY.stop }));
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("m1");
    expect(card()).toHaveTextContent("Half.");
    expect(card()).toHaveTextContent(COACH_COPY.stopped);
    expect(await reviewNov()).toBeEnabled();
  });

  it("shows Rust's error, from the command or the stream; asking again is up to the user", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachMonthlyReview).mockRejectedValueOnce(
      appError("validation", "That month isn't over yet.", { month: "That month isn't over yet." }),
    );
    renderPage();
    await user.click(await reviewNov());
    expect(await within(card()).findByTestId("coach-problem")).toHaveTextContent(
      "That month isn't over yet.",
    );
    await settle();
    expect(ipc.coachMonthlyReview).toHaveBeenCalledTimes(1);

    await user.click(await reviewNov());
    await emit(
      reviewEvent("m1", "error", {
        error: { ...appError("api", "Coach is down."), requestId: "r-9" },
      }),
    );
    expect(within(card()).getByTestId("coach-problem")).toHaveTextContent(
      "Coach is down. Request ID: r-9",
    );
    expect(await reviewNov()).toBeEnabled();
  });

  it("at the limit: says so, a stored review still opens, and Refresh is off", async () => {
    const user = userEvent.setup();
    const limit = COACH_COPY.capReached("$10.00");
    renderPage({ ...ON, capReached: true });
    expect(await within(card()).findByText(limit)).toBeInTheDocument();
    vi.mocked(ipc.coachMonthlyReview).mockResolvedValueOnce({ cached: review("Stored.") });
    await user.click(await reviewNov());
    expect(await within(card()).findByText("Stored.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: COACH_COPY.refresh })).toBeDisabled();
    expect(screen.getByRole("button", { name: COACH_COPY.openSettings })).toBeInTheDocument();
  });

  it("coach off: says what it would do and offers set-up, never asks", async () => {
    renderPage(NEW);
    expect(await within(card()).findByText(COPY.off)).toBeInTheDocument();
    expect(within(card()).getByRole("button", { name: COACH_COPY.setUp })).toBeInTheDocument();
    expect(within(card()).queryByRole("combobox")).not.toBeInTheDocument();
    expect(card()).toHaveTextContent(COACH_COPY.disclaimer);
    await settle();
    expect(ipc.coachMonthlyReview).not.toHaveBeenCalled();
  });

  it("covers only the money in use, and says so when the filter shows the other", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.journalList).mockImplementation((f = {}) =>
      Promise.resolve({ items: ENTRIES.filter((e) => !f.money || e.money === f.money) }),
    );
    renderPage();
    await reviewNov();
    expect(card()).toHaveTextContent(COPY.scope("practice"));
    expect(card()).not.toHaveTextContent(COPY.showMine("practice"));

    await user.click(screen.getByRole("button", { name: JOURNAL_COPY.real }));
    expect(await within(card()).findByText(/Show All or Practice/)).toHaveTextContent(
      `${COPY.scope("practice")} ${COPY.showMine("practice")}`,
    );
    expect(within(card()).queryByRole("combobox")).not.toBeInTheDocument();
    expect(card()).not.toHaveTextContent(COPY.none);

    await user.click(screen.getByRole("button", { name: JOURNAL_COPY.practice }));
    expect(await reviewNov()).toBeInTheDocument();
    expect(card()).not.toHaveTextContent(COPY.scope("practice"));
  });

  it("no finished month yet: says when one can be reviewed", async () => {
    vi.mocked(ipc.journalList).mockResolvedValue({ items: [ENTRIES[0]] });
    renderPage();
    expect(await within(card()).findByText(COPY.none)).toBeInTheDocument();
    expect(within(card()).queryByRole("button", { name: /^Review / })).not.toBeInTheDocument();
  });

  it("a change of money while it runs stops it and shows nothing of it", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await reviewNov());
    await emit(reviewEvent("m1", "streaming", { textDelta: "Practice text." }));
    await emit({ ...GUIDED_REAL, epoch: 2 }, "mode-changed");
    expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("m1");
    await emit(reviewEvent("m1", "done", { answer: review("Practice review.") }));
    expect(card()).not.toHaveTextContent(/Practice text|Practice review/);
  });
});
