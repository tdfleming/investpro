// N1-08: `/plan` (UI_SPEC §10.2 step 3 form): start from draft / accepted / template, save a
// draft, accept (save then accept), list versions, Rust field errors on their fields.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { CoachProposalOf, PlanInput, PlanVersion, PlanVersionSummary } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { COACH_COPY } from "../coach/copy";
import { GUIDED_PRACTICE, NEW, ON, appError, deferred } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { PLAN_COPY } from "./planCopy";
import { PlanPage } from "./PlanPage";
import { needsPlan } from "./queries";

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachPlanDraft: vi.fn(),
  learnGlossary: vi.fn(() => Promise.resolve([])),
  modeGet: vi.fn(() => new Promise(() => {})),
  planGet: vi.fn(),
  planListVersions: vi.fn(),
  planTemplate: vi.fn(),
  planSaveDraft: vi.fn(),
  planAccept: vi.fn(),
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

function version(n: number, status: PlanVersion["status"], over: Partial<PlanInput> = {}) {
  return {
    ...TEMPLATE,
    ...over,
    version: n,
    status,
    createdAt: "2026-12-10T15:00:00Z",
    ...(status === "accepted" ? { acceptedAt: "2026-12-10T15:05:00Z" } : {}),
  } satisfies PlanVersion;
}

function renderPage(client = createQueryClient()) {
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/plan"]}>
        <PlanPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const core = () => screen.getByLabelText(/^Broad funds \(core\)/);
const cash = () => screen.getByLabelText(/^Cash/);

beforeEach(() => {
  vi.clearAllMocks();
  useModeStore.getState().setState(GUIDED_PRACTICE);
  vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
  vi.mocked(ipc.coachPlanDraft).mockReset();
  vi.mocked(ipc.planGet).mockResolvedValue({ accepted: null, draft: null });
  vi.mocked(ipc.planListVersions).mockResolvedValue([]);
  vi.mocked(ipc.planTemplate).mockResolvedValue(TEMPLATE);
});

describe("the coach's draft", () => {
  const draft = (over: Partial<PlanInput> = {}): CoachProposalOf<"plan_change"> => ({
    kind: "plan_change",
    proposalId: "prop-1",
    plan: {
      ...TEMPLATE,
      targetMix: { corePct: "80", companiesPct: "10", cashPct: "10" },
      source: "coach",
      ...over,
    },
    changes: [],
  });
  const BADGE = "Drafted by the coach · check it";
  const starterButton = () => screen.findByRole("button", { name: COACH_COPY.planUseStarter });

  beforeEach(() => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(ON);
  });

  it("waits with a message, then starts from the draft; accepting it untouched keeps its source", async () => {
    const user = userEvent.setup();
    const answered = deferred<CoachProposalOf<"plan_change">>();
    vi.mocked(ipc.coachPlanDraft).mockReturnValue(answered.promise);
    vi.mocked(ipc.planSaveDraft).mockImplementation((plan) =>
      Promise.resolve({ ...plan, version: 1, status: "draft", createdAt: "2026-12-10T15:00:00Z" }),
    );
    renderPage();
    expect(await screen.findByText(COACH_COPY.planDrafting)).toBeInTheDocument();
    expect(screen.queryByLabelText(/^Cash/)).not.toBeInTheDocument();
    answered.resolve(draft());
    expect(await screen.findByText(BADGE)).toBeInTheDocument();
    expect(screen.getByText(COACH_COPY.disclaimer)).toBeInTheDocument();
    expect(core()).toHaveValue("80");
    await user.click(screen.getByRole("button", { name: "Save as draft" }));
    await waitFor(() => expect(ipc.planSaveDraft).toHaveBeenCalledExactlyOnceWith(draft().plan));
    expect(await screen.findByText(PLAN_COPY.draftSaved)).toBeInTheDocument();
  });

  it("the starter plan can be used meanwhile; the late draft never replaces it by itself", async () => {
    const user = userEvent.setup();
    const answered = deferred<CoachProposalOf<"plan_change">>();
    vi.mocked(ipc.coachPlanDraft).mockReturnValue(answered.promise);
    renderPage();
    await user.click(await starterButton());
    expect(screen.getByText("Starter plan")).toBeInTheDocument();
    expect(screen.getByText(COACH_COPY.planStillDrafting)).toBeInTheDocument();
    await user.clear(cash());
    await user.type(cash(), "7");
    answered.resolve(draft());
    const useDraft = await screen.findByRole("button", { name: COACH_COPY.planUseDraft });
    expect(cash()).toHaveValue("7");
    await user.click(useDraft);
    expect(core()).toHaveValue("80");
    expect(screen.getByText(BADGE)).toBeInTheDocument();
    expect(screen.queryByText(COACH_COPY.planDraftReady)).not.toBeInTheDocument();
  });

  it("a failure gives the starter plan; only Try again asks again, and the form stays", async () => {
    const user = userEvent.setup();
    // What Rust sends (M3): the starter plan, and why the coach gave none.
    vi.mocked(ipc.coachPlanDraft).mockResolvedValueOnce({
      ...draft({ source: "template" }),
      coachError: appError("api", "Coach is down."),
    });
    const client = createQueryClient();
    const first = renderPage(client);
    expect(await screen.findByText(`${COACH_COPY.planDraftFailed} Coach is down.`)).toBeVisible();
    expect(screen.getByText("Starter plan")).toBeInTheDocument();
    first.unmount();
    renderPage(client);
    await screen.findByText("Starter plan");
    await act(() => client.invalidateQueries());
    expect(ipc.coachPlanDraft).toHaveBeenCalledTimes(1);
    await user.clear(cash());
    await user.type(cash(), "7");
    vi.mocked(ipc.coachPlanDraft).mockResolvedValueOnce(draft());
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(COACH_COPY.planDraftReady)).toBeInTheDocument();
    expect(cash()).toHaveValue("7");
    expect(ipc.coachPlanDraft).toHaveBeenCalledTimes(2);
  });

  it("Rust sent the template after all: it is the starter plan", async () => {
    vi.mocked(ipc.coachPlanDraft).mockResolvedValue(draft({ source: "template" }));
    renderPage();
    expect(await screen.findByText("Starter plan")).toBeInTheDocument();
    expect(screen.queryByText(COACH_COPY.planDraftReady)).not.toBeInTheDocument();
    // Without `coachError` (the coach was turned off meanwhile) it isn't a failure.
    expect(screen.queryByText(new RegExp(COACH_COPY.planDraftFailed))).not.toBeInTheDocument();
  });

  it("a rejected call fails the same way", async () => {
    vi.mocked(ipc.coachPlanDraft).mockRejectedValueOnce(appError("internal", "Broke."));
    renderPage();
    expect(await screen.findByText(`${COACH_COPY.planDraftFailed} Broke.`)).toBeVisible();
    expect(screen.getByText("Starter plan")).toBeInTheDocument();
  });

  it.each([
    ["a saved draft", () => ({ accepted: null, draft: version(2, "draft") })],
    ["an accepted plan", () => ({ accepted: version(1, "accepted"), draft: null })],
  ])("is not asked for with %s", async (_, plans) => {
    vi.mocked(ipc.planGet).mockResolvedValue(plans());
    renderPage();
    expect(await screen.findByLabelText(/^Cash/)).toHaveValue("10");
    expect(ipc.coachPlanDraft).not.toHaveBeenCalled();
  });

  it("is not asked for without a profile", async () => {
    vi.mocked(ipc.planTemplate).mockRejectedValue(appError("blocked", PLAN_COPY.noProfile));
    renderPage();
    expect(await screen.findByText(PLAN_COPY.noProfile)).toBeInTheDocument();
    expect(ipc.coachPlanDraft).not.toHaveBeenCalled();
  });
});

describe("PlanPage", () => {
  it("starts from the template with the §10.2 copy, all 'I won't' items locked on", async () => {
    renderPage();
    expect(screen.getByRole("heading", { name: "My plan" })).toBeInTheDocument();
    expect(
      screen.getByText(
        "This is your plan. Guided mode uses it to check every trade. You can change it later.",
      ),
    ).toBeInTheDocument();
    expect(await screen.findByText("Starter plan")).toBeInTheDocument();
    expect(core()).toHaveValue("70");
    expect(screen.getByLabelText(/^Single companies/)).toHaveValue("20");
    expect(cash()).toHaveValue("10");
    expect(screen.getByLabelText(/^Most in any one company/)).toHaveValue("10");
    expect(screen.getByLabelText(/^Never more than/)).toHaveValue("35");
    expect(screen.getByLabelText(/^Pause before orders bigger than/)).toHaveValue("20");
    expect(screen.getByRole("button", { name: "Quarter" })).toHaveAttribute("aria-pressed", "true");
    for (const item of ["Margin", "Short selling", "Options", "Day trading", "OTC stocks"]) {
      const box = screen.getByRole("checkbox", { name: item });
      expect(box).toBeChecked();
      expect(box).toBeDisabled();
    }
    expect(screen.getByText("Guided mode keeps these off.")).toBeInTheDocument();
    expect(
      screen.getByText(
        "These come from your plan. Guided mode won't let you go past the 'Never more than' line.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "In my own words" })).toHaveValue(
      "I invest for retirement.",
    );
    expect(screen.getByText("No saved plans yet.")).toBeInTheDocument();
    expect(unnamedControls()).toEqual([]);
  });

  it("prefers the draft, then the accepted plan, over the template", async () => {
    vi.mocked(ipc.planGet).mockResolvedValue({
      accepted: version(1, "accepted", { source: "user" }),
      draft: version(2, "draft", {
        targetMix: { corePct: "60", companiesPct: "10", cashPct: "30" },
      }),
    });
    renderPage();
    await waitFor(() => expect(core()).toHaveValue("60"));
    expect(screen.getByText("You're editing a saved draft. It isn't used until you accept it."));
    expect(ipc.planTemplate).not.toHaveBeenCalled();
  });

  it("checks the mix adds up to 100 before calling Rust", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.clear(await screen.findByLabelText(/^Cash/));
    await user.type(cash(), "5");
    await user.click(screen.getByRole("button", { name: "Save as draft" }));
    expect(await screen.findByText("These must add up to 100%.")).toBeInTheDocument();
    expect(ipc.planSaveDraft).not.toHaveBeenCalled();
  });

  it("saves a draft as the user's plan once edited", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.planSaveDraft).mockImplementation((plan) =>
      Promise.resolve({ ...plan, version: 1, status: "draft", createdAt: "2026-12-10T15:00:00Z" }),
    );
    renderPage();
    await user.clear(await screen.findByLabelText(/^Broad funds \(core\)/));
    await user.type(core(), "65");
    await user.clear(cash());
    await user.type(cash(), "15");
    await user.click(screen.getByRole("button", { name: "Month" }));
    await user.click(screen.getByRole("button", { name: "Save as draft" }));
    await waitFor(() => expect(ipc.planSaveDraft).toHaveBeenCalledTimes(1));
    expect(vi.mocked(ipc.planSaveDraft).mock.calls[0][0]).toEqual({
      ...TEMPLATE,
      targetMix: { corePct: "65", companiesPct: "20", cashPct: "15" },
      reviewEvery: "month",
      source: "user",
    });
    expect(ipc.planAccept).not.toHaveBeenCalled();
    expect(
      await screen.findByText("Draft saved. It isn't used until you accept it."),
    ).toBeInTheDocument();
    // The list refreshes after a save.
    await waitFor(() => expect(ipc.planListVersions).toHaveBeenCalledTimes(2));
  });

  it("Accept plan saves the draft, then accepts that version", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.planSaveDraft).mockResolvedValue(version(3, "draft"));
    vi.mocked(ipc.planAccept).mockResolvedValue(version(3, "accepted"));
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Accept plan" }));
    await waitFor(() => expect(ipc.planAccept).toHaveBeenCalledWith(3, "2026-12-10T15:00:00Z"));
    // Untouched template keeps its source.
    expect(vi.mocked(ipc.planSaveDraft).mock.calls[0][0].source).toBe("template");
    expect(
      await screen.findByText("Plan accepted. Guided mode now checks your trades against it."),
    ).toBeInTheDocument();
  });

  it("puts Rust's field errors on their fields", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.planSaveDraft).mockRejectedValue({
      kind: "validation",
      message: "Some fields need attention.",
      details: {
        "limits.hardCeilingPct": "Use a number from 12 to 35.",
        "targetMix.corePct": "Use a number from 0 to 100.",
        targetMix: "These must add up to 100%.",
        title: "Give your plan a title.",
      },
    });
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Save as draft" }));
    const ceiling = screen.getByLabelText(/^Never more than/);
    await waitFor(() => expect(ceiling).toHaveAttribute("aria-invalid", "true"));
    expect(ceiling).toHaveAccessibleDescription("Use a number from 12 to 35.");
    expect(core()).toHaveAccessibleDescription("Use a number from 0 to 100.");
    expect(screen.getByLabelText("Plan name")).toHaveAccessibleDescription(
      "Give your plan a title.",
    );
    expect(screen.getByText("These must add up to 100%.")).toBeInTheDocument();
    expect(ipc.planAccept).not.toHaveBeenCalled();
  });

  it("shows a non-field error as the form message", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.planSaveDraft).mockResolvedValue(version(2, "draft"));
    vi.mocked(ipc.planAccept).mockRejectedValue({
      kind: "blocked",
      message: "Only the current draft plan can be accepted. Reload the plan and try again.",
    });
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Accept plan" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Only the current draft plan can be accepted. Reload the plan and try again.",
    );
  });

  it("lists versions newest first with their status", async () => {
    const rows: PlanVersionSummary[] = [
      { version: 3, status: "draft", title: "Next", createdAt: "2026-12-10T16:00:00Z" },
      {
        version: 2,
        status: "accepted",
        title: "My plan",
        createdAt: "2026-12-09T16:00:00Z",
        acceptedAt: "2026-12-09T16:05:00Z",
      },
      { version: 1, status: "superseded", title: "Old", createdAt: "2026-12-01T16:00:00Z" },
    ];
    vi.mocked(ipc.planListVersions).mockResolvedValue(rows);
    renderPage();
    const table = await screen.findByRole("table", { name: "Plan history" });
    const body = within(table).getAllByRole("row").slice(1);
    expect(body.map((r) => within(r).getAllByRole("cell")[0].textContent)).toEqual([
      "Version 3",
      "Version 2",
      "Version 1",
    ]);
    expect(within(body[0]).getByText("DRAFT")).toBeInTheDocument();
    expect(within(body[1]).getByText("IN USE")).toBeInTheDocument();
    expect(within(body[2]).getByText("REPLACED")).toBeInTheDocument();
  });

  it("without a profile, points to the About you questions", async () => {
    vi.mocked(ipc.planTemplate).mockRejectedValue({
      kind: "blocked",
      message: "Answer the About you questions first.",
    });
    renderPage();
    expect(await screen.findByText("Answer the About you questions first.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Answer the questions" })).toHaveAttribute(
      "href",
      "/welcome",
    );
  });
});

describe("needsPlan (skip state for Today's 'Finish your plan' card)", () => {
  it("is true until a plan is accepted", () => {
    expect(needsPlan(undefined)).toBeUndefined();
    expect(needsPlan({ accepted: null, draft: version(1, "draft") })).toBe(true);
    expect(needsPlan({ accepted: version(1, "accepted"), draft: null })).toBe(false);
  });
});
