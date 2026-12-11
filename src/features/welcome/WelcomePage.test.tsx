// N1-08: `/welcome` first run (UI_SPEC §10.2): steps 1–3 with exact copy, skip, Rust field
// errors on their questions, accept → step 4 (N2-03, `MoneyStep.test.tsx`) → Today.
import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { InvestorProfile, PlanInput } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { COACH_COPY } from "../coach/copy";
import { GUIDED_PRACTICE, NEW, ON } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { useFirstRunStore } from "./firstRun";
import { WelcomePage } from "./WelcomePage";

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachPlanDraft: vi.fn(),
  learnGlossary: vi.fn(() => Promise.resolve([])),
  modeGet: vi.fn(() => new Promise(() => {})),
  profileGet: vi.fn(),
  profileSave: vi.fn(),
  planGet: vi.fn(),
  planListVersions: vi.fn(),
  planTemplate: vi.fn(),
  planSaveDraft: vi.fn(),
  planAccept: vi.fn(),
  modeSetMoney: vi.fn(),
  paperGetAccount: vi.fn(() => Promise.resolve(null)),
  paperCreateAccount: vi.fn(() => Promise.resolve({})),
}));

const TEMPLATE: PlanInput = {
  title: "My plan",
  summary: "I invest for retirement.",
  targetMix: { corePct: "70", companiesPct: "20", cashPct: "10" },
  limits: { positionLimitPct: "10", hardCeilingPct: "35", coolOffOverPct: "20", driftBandPct: "5" },
  reviewEvery: "quarter",
  wontDo: ["margin", "shorts", "options", "day_trading", "otc"],
  source: "template",
};

const SAVED: InvestorProfile = {
  goals: ["learning", "retirement"],
  horizonYears: 15,
  experience: "some",
  drop20Reaction: "hold",
  riskAnswers: { priority: "balance" },
  riskScore: 68,
  hasEmergencyFund: true,
  hasHighInterestDebt: false,
  updatedAt: "2026-12-10T15:00:00Z",
};

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

function renderWelcome() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={["/welcome"]}>
        <Routes>
          <Route path="/welcome" element={<WelcomePage />} />
          <Route path="/today" element={<h1>Today</h1>} />
        </Routes>
        <Where />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const where = () => screen.getByTestId("where");

async function toStep2(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: "Get started" }));
  await screen.findByRole("heading", { name: "About you" });
}

/** Answers every About you question (radio labels are unique per group by order). */
async function answerAll(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("checkbox", { name: "Retirement" }));
  await user.click(screen.getByRole("checkbox", { name: "Learning how investing works" }));
  await user.click(screen.getByRole("radio", { name: "More than 10 years" }));
  await user.click(screen.getByRole("radio", { name: "A little" }));
  await user.click(screen.getByRole("radio", { name: "Wait it out" }));
  await user.click(screen.getByRole("radio", { name: "A balance" }));
  const yes = screen.getAllByRole("radio", { name: "Yes" });
  const no = screen.getAllByRole("radio", { name: "No" });
  await user.click(yes[0]); // emergency savings: yes
  await user.click(no[1]); // high-interest debt: no
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
  useFirstRunStore.getState().reset();
  vi.mocked(ipc.profileGet).mockResolvedValue(null);
  vi.mocked(ipc.profileSave).mockResolvedValue(SAVED);
  vi.mocked(ipc.planGet).mockResolvedValue({ accepted: null, draft: null });
  vi.mocked(ipc.planTemplate).mockResolvedValue(TEMPLATE);
});

describe("Welcome step 1", () => {
  it("shows the exact welcome copy and no skip", () => {
    renderWelcome();
    expect(screen.getByText("Step 1 of 4")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Welcome to InvestPro" })).toBeInTheDocument();
    expect(
      screen.getByText(
        "InvestPro helps you invest with a plan. You'll answer a few questions, make a simple plan, and practise with pretend money before using real money. It takes about 5 minutes.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Skip for now" })).not.toBeInTheDocument();
  });

  it("holds the safety tour while open", () => {
    const { unmount } = renderWelcome();
    expect(useFirstRunStore.getState().inWelcome).toBe(true);
    unmount();
    expect(useFirstRunStore.getState().inWelcome).toBe(false);
  });
});

describe("Welcome step 2: About you", () => {
  it("shows every §10.2 question, all required", async () => {
    const user = userEvent.setup();
    renderWelcome();
    await toStep2(user);
    expect(screen.getByText("Step 2 of 4")).toBeInTheDocument();
    for (const q of [
      "What are you investing for?",
      "When might you need this money?",
      "How much have you invested before?",
      "If your investments fell 20% in a month, what would you do?",
      "Which matters more to you?",
      "Do you have savings for emergencies (about 3–6 months of costs)?",
      "Do you owe money on credit cards or other high-interest loans?",
    ]) {
      expect(screen.getByRole("group", { name: q })).toBeInTheDocument();
    }
    expect(unnamedControls()).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("Choose at least one.")).toBeInTheDocument();
    expect(screen.getAllByText("Choose an answer.")).toHaveLength(6);
    expect(screen.getByRole("group", { name: "Which matters more to you?" })).toHaveAttribute(
      "aria-invalid",
      "true",
    );
    expect(ipc.profileSave).not.toHaveBeenCalled();
  });

  it("shows the readiness callout for no savings or high-interest debt", async () => {
    const user = userEvent.setup();
    renderWelcome();
    await toStep2(user);
    const text =
      "Many people build emergency savings and pay off high-interest debt before investing. A credit card at 20% interest costs more than most investments earn. You can still continue.";
    expect(screen.queryByText(text)).not.toBeInTheDocument();
    await user.click(screen.getAllByRole("radio", { name: "No" })[0]);
    expect(screen.getByText(text)).toBeInTheDocument();
    await user.click(screen.getAllByRole("radio", { name: "Yes" })[0]);
    expect(screen.queryByText(text)).not.toBeInTheDocument();
    await user.click(screen.getAllByRole("radio", { name: "Yes" })[1]);
    expect(screen.getByText(text)).toBeInTheDocument();
  });

  it("Continue saves the profile (horizon 15, priority in riskAnswers) and opens step 3", async () => {
    const user = userEvent.setup();
    renderWelcome();
    await toStep2(user);
    await answerAll(user);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(ipc.profileSave).toHaveBeenCalledTimes(1));
    expect(vi.mocked(ipc.profileSave).mock.calls[0][0]).toEqual({
      goals: ["retirement", "learning"],
      horizonYears: 15,
      experience: "some",
      drop20Reaction: "hold",
      riskAnswers: { priority: "balance" },
      hasEmergencyFund: true,
      hasHighInterestDebt: false,
    });
    expect(await screen.findByRole("heading", { name: "My plan" })).toHaveFocus();
    expect(screen.getByText("Step 3 of 4")).toBeInTheDocument();
  });

  it("puts Rust's field errors on their questions", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.profileSave).mockRejectedValue({
      kind: "validation",
      message: "Some fields need attention.",
      details: {
        horizonYears: "Use a number from 1 to 50.",
        "riskAnswers.priority": "Choose one of the answers.",
      },
    });
    renderWelcome();
    await toStep2(user);
    await answerAll(user);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    const horizon = screen.getByRole("group", { name: "When might you need this money?" });
    await waitFor(() => expect(horizon).toHaveAttribute("aria-invalid", "true"));
    expect(horizon).toHaveAccessibleDescription("Use a number from 1 to 50.");
    expect(
      screen.getByRole("group", { name: "Which matters more to you?" }),
    ).toHaveAccessibleDescription("Choose one of the answers.");
    expect(screen.getByRole("heading", { name: "About you" })).toBeInTheDocument();
  });

  it("prefills a saved profile", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.profileGet).mockResolvedValue(SAVED);
    renderWelcome();
    await toStep2(user);
    expect(await screen.findByRole("radio", { name: "More than 10 years" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Retirement" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "A balance" })).toBeChecked();
  });

  it("Skip for now goes to Today without saving", async () => {
    const user = userEvent.setup();
    renderWelcome();
    await toStep2(user);
    await user.click(await screen.findByRole("button", { name: "Skip for now" }));
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
    expect(ipc.profileSave).not.toHaveBeenCalled();
  });
});

describe("Welcome step 3: My plan", () => {
  async function toStep3(user: ReturnType<typeof userEvent.setup>) {
    await toStep2(user);
    await answerAll(user);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await screen.findByText("Starter plan");
  }

  it("shows the starter plan with the §10.2 lead", async () => {
    const user = userEvent.setup();
    renderWelcome();
    await toStep3(user);
    expect(
      screen.getByText(
        "This is your plan. Guided mode uses it to check every trade. You can change it later.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(/^Broad funds \(core\)/)).toHaveValue("70");
  });

  it("with the coach on: starts from its draft, and Skip for now doesn't wait for it", async () => {
    const user = userEvent.setup();
    useModeStore.getState().setState(GUIDED_PRACTICE);
    vi.mocked(ipc.coachStatus).mockResolvedValue(ON);
    vi.mocked(ipc.coachPlanDraft).mockResolvedValueOnce({
      kind: "plan_change",
      proposalId: "prop-1",
      plan: { ...TEMPLATE, source: "coach" },
      changes: [],
    });
    const first = renderWelcome();
    await toStep2(user);
    await answerAll(user);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("Drafted by the coach · check it")).toBeInTheDocument();
    expect(ipc.coachPlanDraft).toHaveBeenCalledTimes(1);
    first.unmount();

    vi.mocked(ipc.coachPlanDraft).mockReturnValue(new Promise(() => {}));
    renderWelcome();
    await toStep2(user);
    await answerAll(user);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText(COACH_COPY.planDrafting)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Skip for now" }));
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
  });

  it("Accept plan saves, accepts and opens step 4; Finish (practice) ends on Today", async () => {
    const user = userEvent.setup();
    useModeStore.getState().setState({
      mode: "guided",
      money: "practice",
      canTurnOnPro: false,
      proBlockers: ["check_not_passed"],
      epoch: 0,
    });
    vi.mocked(ipc.planSaveDraft).mockResolvedValue({
      ...TEMPLATE,
      version: 1,
      status: "draft",
      createdAt: "2026-12-10T15:00:00Z",
    });
    vi.mocked(ipc.planAccept).mockResolvedValue({
      ...TEMPLATE,
      version: 1,
      status: "accepted",
      createdAt: "2026-12-10T15:00:00Z",
      acceptedAt: "2026-12-10T15:01:00Z",
    });
    renderWelcome();
    await toStep3(user);
    await user.click(screen.getByRole("button", { name: "Accept plan" }));
    expect(
      await screen.findByRole("heading", { name: "Start with practice money?" }),
    ).toHaveFocus();
    expect(ipc.planAccept).toHaveBeenCalledWith(1, "2026-12-10T15:00:00Z");
    expect(screen.getByText("Step 4 of 4")).toBeInTheDocument();
    expect(where()).toHaveTextContent("/welcome");
    expect(screen.queryByRole("button", { name: "Skip for now" })).not.toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Practice (recommended)" })).toBeChecked();
    await user.click(screen.getByRole("button", { name: "Finish" }));
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
    expect(ipc.modeSetMoney).not.toHaveBeenCalled();
  });

  it("Skip for now goes to Today without saving a plan", async () => {
    const user = userEvent.setup();
    renderWelcome();
    await toStep3(user);
    await user.click(screen.getByRole("button", { name: "Skip for now" }));
    await waitFor(() => expect(where()).toHaveTextContent("/today"));
    expect(ipc.planSaveDraft).not.toHaveBeenCalled();
    expect(ipc.planAccept).not.toHaveBeenCalled();
  });
});
