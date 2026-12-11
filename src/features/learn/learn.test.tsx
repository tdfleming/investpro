// N6-01: Learn (UI_SPEC §10.15): the list grouped by topic with done marks, a lesson with its
// quiz (wrong and right), "Ask the coach about this lesson" (opens the dock, asks nothing),
// "From the lesson: {title}" under coach answers, and "Open lesson" links from the glossary.
// Every screen in its four states. Only `learn_*` and `coach_status` are mocked.
import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TermLessonContext, Term } from "../../components";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { GlossaryTerm, Lesson, LessonSummary, PlanHealth } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { Answer } from "../coach/CoachParts";
import { useCoachStore } from "../coach/coachStore";
import { GUIDED_PRACTICE, NEW, ON, answer } from "../coach/testUtils";
import { useOmniStore } from "../omni/omniStore";
import { useModeStore } from "../shell/modeStore";
import { AttentionCard } from "../today/AttentionCard";
import { FactList } from "../trade/FactList";
import { LearnPage } from "./LearnPage";
import { LessonLink } from "./LessonLink";
import { LessonPage } from "./LessonPage";

vi.mock("../../lib/ipc", () => ({
  learnLessons: vi.fn(),
  learnLesson: vi.fn(),
  learnMarkDone: vi.fn(),
  learnGlossary: vi.fn(),
  coachStatus: vi.fn(),
  coachAsk: vi.fn(),
  coachFeedback: vi.fn(),
}));

const LESSONS: LessonSummary[] = [
  {
    id: "limit-vs-market",
    title: "Limit vs market orders",
    minutes: 4,
    topic: "orders",
    done: false,
  },
  { id: "what-is-a-stock", title: "What is a stock?", minutes: 3, topic: "basics", done: true },
  { id: "index-funds", title: "What is an index fund?", minutes: 4, topic: "basics", done: false },
  { id: "wash-sale", title: "What is a wash sale?", minutes: 5, topic: "taxes", done: false },
];

const LESSON: Lesson = {
  id: "index-funds",
  title: "What is an index fund?",
  minutes: 4,
  topic: "basics",
  body: "An index fund holds **many** companies.\n\n- One fund\n- Many companies",
  quiz: [
    {
      id: "q1",
      text: "What does an index fund hold?",
      options: [
        { id: "a", text: "One company" },
        { id: "b", text: "Many companies" },
      ],
    },
    {
      id: "q2",
      text: "Can its price go down?",
      options: [
        { id: "a", text: "Yes" },
        { id: "b", text: "No" },
      ],
    },
  ],
  done: false,
};

const GLOSSARY: GlossaryTerm[] = [
  {
    id: "index-fund",
    term: "Index fund",
    short: "A fund that follows an index.",
    long: "",
    lessonId: "index-funds",
  },
  { id: "earnings", term: "Earnings", short: "A company's profit.", long: "" },
];

const never = <T,>() => new Promise<T>(() => {});

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

function renderAt(path: string, client: QueryClient = createQueryClient()) {
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/learn" element={<LearnPage />} />
          <Route path="/learn/:lessonId" element={<LessonPage />} />
        </Routes>
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return client;
}

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(ipc.learnLessons).mockResolvedValue(LESSONS);
  vi.mocked(ipc.learnLesson).mockResolvedValue(LESSON);
  vi.mocked(ipc.learnGlossary).mockResolvedValue(GLOSSARY);
  vi.mocked(ipc.coachStatus).mockResolvedValue(ON);
  useModeStore.getState().reset();
  useModeStore.getState().setState(GUIDED_PRACTICE);
  useOmniStore.getState().reset();
  useCoachStore.getState().clearConversation();
});

describe("Learn list (/learn)", () => {
  it("groups lessons by topic in the spec's order, with minutes and done marks", async () => {
    renderAt("/learn");
    expect(screen.getByRole("heading", { level: 1, name: "Learn" })).toBeInTheDocument();
    await screen.findByRole("link", { name: "What is a stock?" });
    expect(screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toEqual([
      "Basics",
      "Placing orders",
      "Taxes basics",
    ]);
    const basics = screen.getByRole("region", { name: "Basics" });
    expect(
      within(basics)
        .getAllByRole("link")
        .map((l) => l.textContent),
    ).toEqual(["What is a stock?", "What is an index fund?"]);
    expect(within(basics).getByText("3 min read")).toBeInTheDocument();
    // Done is text, not only a colour.
    const done = within(basics).getAllByTestId("lesson-done");
    expect(done).toHaveLength(1);
    expect(done[0]).toHaveTextContent("Done");
    expect(unnamedControls()).toEqual([]);
  });

  it("a lesson link opens /learn/:id", async () => {
    const user = userEvent.setup();
    renderAt("/learn");
    await user.click(await screen.findByRole("link", { name: "What is a wash sale?" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/learn/wash-sale");
  });

  it("loading: skeletons", () => {
    vi.mocked(ipc.learnLessons).mockReturnValue(never());
    renderAt("/learn");
    expect(screen.getByTestId("learn-loading")).toBeInTheDocument();
  });

  it("error: Rust's message and Retry", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnLessons).mockRejectedValueOnce({ kind: "internal", message: "No lessons." });
    renderAt("/learn");
    expect(await screen.findByRole("alert")).toHaveTextContent("No lessons.");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: "What is a stock?" })).toBeInTheDocument();
  });

  it("empty: one sentence", async () => {
    vi.mocked(ipc.learnLessons).mockResolvedValue([]);
    renderAt("/learn");
    expect(await screen.findByText("No lessons yet.")).toBeInTheDocument();
  });
});

describe("A lesson (/learn/:lessonId)", () => {
  it("shows the title, minutes and the body in the restricted renderer", async () => {
    renderAt("/learn/index-funds");
    expect(
      await screen.findByRole("heading", { level: 1, name: "What is an index fund?" }),
    ).toBeInTheDocument();
    expect(ipc.learnLesson).toHaveBeenCalledWith("index-funds");
    expect(screen.getByText("4 min read")).toBeInTheDocument();
    expect(screen.getByText("many").tagName).toBe("STRONG");
    expect(screen.getByRole("list")).toHaveTextContent("Many companies");
    expect(screen.getByRole("link", { name: "All lessons" })).toHaveAttribute("href", "/learn");
    expect(screen.queryByTestId("lesson-done")).toBeNull();
    expect(unnamedControls()).toEqual([]);
  });

  it("the quiz is radio groups named by their question, keyboard reachable", async () => {
    const user = userEvent.setup();
    renderAt("/learn/index-funds");
    const q1 = await screen.findByRole("group", { name: "1. What does an index fund hold?" });
    expect(
      within(q1)
        .getAllByRole("radio")
        .map((r) => r.getAttribute("value")),
    ).toEqual(["a", "b"]);
    await user.click(within(q1).getByRole("radio", { name: "Many companies" }));
    expect(within(q1).getByRole("radio", { name: "Many companies" })).toBeChecked();
    // Arrow keys move within the group (native radios).
    await user.keyboard("{ArrowUp}");
    expect(within(q1).getByRole("radio", { name: "One company" })).toBeChecked();
  });

  it("wrong answers: Rust marks them, the rest stay, nothing is done", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnMarkDone).mockResolvedValue({ done: false, wrong: ["q2"] });
    const client = renderAt("/learn/index-funds");
    const invalidate = vi.spyOn(client, "invalidateQueries");
    const q1 = await screen.findByRole("group", { name: /What does an index fund hold/ });
    await user.click(within(q1).getByRole("radio", { name: "Many companies" }));
    const q2 = screen.getByRole("group", { name: /Can its price go down/ });
    await user.click(within(q2).getByRole("radio", { name: "No" }));
    await user.click(screen.getByRole("button", { name: "Mark as done" }));
    expect(ipc.learnMarkDone).toHaveBeenCalledWith("index-funds", { q1: "b", q2: "b" });
    expect(await screen.findByText("1 answer needs another look.")).toBeInTheDocument();
    expect(q2).toHaveAttribute("aria-invalid", "true");
    expect(q2).toHaveAccessibleDescription("Needs another look.");
    expect(q1).not.toHaveAttribute("aria-invalid");
    expect(screen.queryByTestId("lesson-done")).toBeNull();
    expect(invalidate).not.toHaveBeenCalled();
  });

  it("unanswered questions count as wrong (Rust lists them)", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnMarkDone).mockResolvedValue({ done: false, wrong: ["q1", "q2"] });
    renderAt("/learn/index-funds");
    await user.click(await screen.findByRole("button", { name: "Mark as done" }));
    expect(ipc.learnMarkDone).toHaveBeenCalledWith("index-funds", {});
    expect(await screen.findByText("2 answers need another look.")).toBeInTheDocument();
  });

  it("right answers: done, and the list and graduation are read again", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnMarkDone).mockResolvedValue({ done: true, wrong: [] });
    const client = renderAt("/learn/index-funds");
    const invalidate = vi.spyOn(client, "invalidateQueries");
    const q1 = await screen.findByRole("group", { name: /What does an index fund hold/ });
    await user.click(within(q1).getByRole("radio", { name: "Many companies" }));
    const q2 = screen.getByRole("group", { name: /Can its price go down/ });
    await user.click(within(q2).getByRole("radio", { name: "Yes" }));
    await user.click(screen.getByRole("button", { name: "Mark as done" }));
    expect(await screen.findByText("Lesson done.")).toBeInTheDocument();
    expect(screen.getByTestId("lesson-done")).toHaveTextContent("Done");
    const keys = invalidate.mock.calls.map(([f]) => f?.queryKey);
    expect(keys).toEqual(
      expect.arrayContaining([
        ["learn", "lessons"],
        ["learn", "lesson", "index-funds"],
        ["learn", "graduation"],
      ]),
    );
  });

  it("a lesson already done shows the done mark; a lesson without a quiz can still be marked", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnLesson).mockResolvedValue({ ...LESSON, quiz: [], done: true });
    vi.mocked(ipc.learnMarkDone).mockResolvedValue({ done: true, wrong: [] });
    renderAt("/learn/index-funds");
    expect(await screen.findByTestId("lesson-done")).toBeInTheDocument();
    expect(screen.queryByRole("group")).toBeNull();
    expect(screen.queryByText("Check what you learned")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Mark as done" }));
    expect(ipc.learnMarkDone).toHaveBeenCalledWith("index-funds", {});
  });

  it("a failed mark shows Rust's message", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnMarkDone).mockRejectedValue({ kind: "internal", message: "Not saved." });
    renderAt("/learn/index-funds");
    await user.click(await screen.findByRole("button", { name: "Mark as done" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Not saved.");
  });

  it("loading: skeletons", () => {
    vi.mocked(ipc.learnLesson).mockReturnValue(never());
    renderAt("/learn/index-funds");
    expect(screen.getByTestId("lesson-loading")).toBeInTheDocument();
  });

  it("error (an unknown id too): Rust's message, Retry and the way back", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.learnLesson).mockRejectedValueOnce({
      kind: "validation",
      message: "That lesson isn't in the app.",
    });
    renderAt("/learn/nope");
    expect(await screen.findByRole("alert")).toHaveTextContent("That lesson isn't in the app.");
    expect(screen.getByRole("heading", { level: 1, name: "Learn" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "All lessons" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("heading", { name: "What is an index fund?" })).toBeVisible();
  });

  it("Ask the coach about this lesson opens the dock at the question box and asks nothing", async () => {
    const user = userEvent.setup();
    renderAt("/learn/index-funds");
    const ask = await screen.findByRole("button", { name: "Ask the coach about this lesson" });
    const before = useCoachStore.getState().focusSeq;
    await user.click(ask);
    expect(useOmniStore.getState().open).toBe(true);
    expect(useCoachStore.getState().tab).toBe("coach");
    expect(useCoachStore.getState().focusSeq).toBe(before + 1);
    expect(useCoachStore.getState().turns).toEqual([]);
    expect(ipc.coachAsk).not.toHaveBeenCalled();
  });

  it("no coach button while the coach is off", async () => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    renderAt("/learn/index-funds");
    await screen.findByRole("button", { name: "Mark as done" });
    await waitFor(() => expect(ipc.coachStatus).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: "Ask the coach about this lesson" })).toBeNull();
  });
});

describe("Lesson links", () => {
  function renderWith(node: React.ReactNode) {
    render(
      <QueryClientProvider client={createQueryClient()}>
        <MemoryRouter initialEntries={["/today"]}>
          {node}
          <Where />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  }

  it("Open lesson: the glossary's lesson for the term, named by its title", async () => {
    const user = userEvent.setup();
    renderWith(<LessonLink termId="index-fund" />);
    const link = await screen.findByRole("button", { name: "Open lesson: What is an index fund?" });
    expect(link).toHaveTextContent("Open lesson");
    await user.click(link);
    expect(screen.getByTestId("where")).toHaveTextContent("/learn/index-funds");
  });

  it("nothing for a term without a lesson, or no term; lessons aren't even read", async () => {
    renderWith(
      <>
        <LessonLink termId="earnings" />
        <LessonLink termId={null} />
      </>,
    );
    await waitFor(() => expect(ipc.learnGlossary).toHaveBeenCalled());
    expect(screen.queryByRole("button")).toBeNull();
    expect(ipc.learnLessons).not.toHaveBeenCalled();
  });

  it("nothing when the linked lesson isn't in the app", async () => {
    vi.mocked(ipc.learnLessons).mockResolvedValue(LESSONS.filter((l) => l.id !== "index-funds"));
    renderWith(<LessonLink termId="index-fund" />);
    await waitFor(() => expect(ipc.learnLessons).toHaveBeenCalled());
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("Today's attention list and journal facts offer Open lesson where the idea has one", async () => {
    vi.mocked(ipc.learnGlossary).mockResolvedValue([
      ...GLOSSARY,
      { id: "wash-sale", term: "Wash sale", short: "…", long: "", lessonId: "wash-sale" },
      { id: "volatility", term: "Volatility", short: "…", long: "" },
    ]);
    const health: PlanHealth = {
      at: "2026-12-10T15:00:00Z",
      status: "slightly_off",
      reasons: [],
      mix: null,
      money: "practice",
    };
    renderWith(
      <>
        <AttentionCard
          health={health}
          items={[
            { reason: { kind: "big_move", severity: "info", figures: {} }, sentence: "Moved." },
            { reason: { kind: "key_expiring", severity: "warn", figures: {} }, sentence: "Key." },
          ]}
          isPending={false}
          error={null}
          onRetry={() => {}}
        />
        <FactList
          name="Apple Inc. (AAPL)"
          lessonLinks
          facts={[
            { kind: "wash_sale_may", level: "warn", figures: {} },
            { kind: "fits_plan", level: "ok", figures: {} },
          ]}
        />
        <FactList name="Apple" facts={[{ kind: "wash_sale_may", level: "warn", figures: {} }]} />
      </>,
    );
    // volatility links no lesson; key_expiring and fits_plan have no term.
    expect(
      await screen.findByRole("button", { name: "Open lesson: What is a wash sale?" }),
    ).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: /^Open lesson/ })).toHaveLength(1);
  });

  it("glossary Read more uses the Shell's TermLessonContext", async () => {
    const user = userEvent.setup();
    const read = vi.fn();
    renderWith(
      <TermLessonContext.Provider value={read}>
        <Term termId="index-fund" />
      </TermLessonContext.Provider>,
    );
    await user.hover(await screen.findByText("Index fund"));
    await user.click(screen.getByRole("button", { name: "Read more" }));
    expect(read).toHaveBeenCalledWith("index-funds");
  });

  it("coach answers that used a lesson say so and link back", async () => {
    renderWith(
      <Answer
        answer={answer({
          citations: [
            { id: "c1", source: "lesson", label: "What is an index fund?", asOf: "2026-12-10" },
            { id: "c2", source: "lesson", label: "What is an index fund?", asOf: "2026-12-10" },
            { id: "c3", source: "lesson", label: "An old lesson", asOf: "2026-12-10" },
          ],
        })}
      />,
    );
    const from = await screen.findByRole("link", {
      name: "From the lesson: What is an index fund?",
    });
    expect(from).toHaveAttribute("href", "/learn/index-funds");
    // A title that matches no lesson stays plain text; duplicates show once.
    expect(screen.getByText("From the lesson: An old lesson").tagName).toBe("LI");
    expect(screen.getAllByText(/From the lesson: What is an index fund/)).toHaveLength(1);
  });

  it("answers without a lesson show no line and read no lessons", () => {
    renderWith(<Answer answer={answer()} />);
    expect(screen.queryByTestId("from-lesson")).toBeNull();
    expect(ipc.learnLessons).not.toHaveBeenCalled();
  });
});
