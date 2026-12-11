// N3-05: the Journal (UI_SPEC §10.8 without the coach parts): list newest first with the
// outcome and PRACTICE badges, the money filter, expand, saving a reflection (only
// `outcomeNote`), adding a note, paging, and the empty / error states.
import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PRACTICE_BADGE_LABEL } from "../../components/PracticeBadge";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Instrument, JournalEntry } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { NEW } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { JOURNAL_COPY } from "./copy";
import { JournalPage } from "./JournalPage";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("../../lib/ipc", () => ({
  journalList: vi.fn(),
  journalAdd: vi.fn(),
  journalUpdate: vi.fn(),
  getInstrument: vi.fn(),
  coachStatus: vi.fn(),
}));

const AAPL = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";

const TRADE: JournalEntry = {
  id: "j-2",
  money: "practice",
  kind: "trade",
  instrumentId: AAPL,
  symbol: "AAPL",
  side: "BUY",
  reason: "long_term_belief",
  reasonNote: "Steady company",
  facts: [
    { kind: "fits_plan", level: "ok", figures: { weightPct: "4.2", limitPct: "10" } },
    { kind: "chasing", level: "warn", figures: { pct: "11" } },
  ],
  coachSummary: "**Not** markup",
  priceAtTime: "210.14",
  quantity: "2",
  estimatedAmount: "422.40",
  planVersion: 3,
  clientOrderIds: ["pp-1"],
  outcome: "filled",
  createdAt: "2026-12-10T15:00:00Z",
  updatedAt: "2026-12-10T15:00:00Z",
};
const REAL_SELL: JournalEntry = {
  ...TRADE,
  id: "j-1",
  money: "real",
  side: "SELL",
  reason: "need_cash",
  reasonNote: undefined,
  facts: [],
  coachSummary: undefined,
  outcome: "unknown",
  clientOrderIds: ["ip-1"],
  createdAt: "2026-12-09T15:00:00Z",
};
const NOTE: JournalEntry = {
  id: "j-3",
  money: "real",
  kind: "note",
  note: "Read the annual report.",
  facts: [],
  clientOrderIds: [],
  outcome: null,
  createdAt: "2026-12-10T16:00:00Z",
  updatedAt: "2026-12-10T16:00:00Z",
};

function renderPage() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter>
        <JournalPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("JournalPage", () => {
  beforeEach(() => {
    useModeStore.getState().setState({
      mode: "guided",
      money: "practice",
      canTurnOnPro: false,
      proBlockers: [],
      epoch: 0,
    });
    vi.mocked(ipc.journalList)
      .mockReset()
      .mockResolvedValue({ items: [NOTE, TRADE, REAL_SELL] });
    vi.mocked(ipc.journalAdd).mockReset();
    vi.mocked(ipc.journalUpdate).mockReset();
    vi.mocked(ipc.coachStatus).mockReset().mockResolvedValue(NEW);
    vi.mocked(ipc.getInstrument)
      .mockReset()
      .mockResolvedValue({ id: AAPL, symbol: "AAPL", name: "Apple Inc." } as Instrument);
  });

  it("lists entries newest first with reason, outcome and PRACTICE badges", async () => {
    renderPage();
    expect(screen.getByRole("heading", { name: "Journal" })).toBeInTheDocument();
    expect(screen.getByText(JOURNAL_COPY.lead)).toBeInTheDocument();
    const rows = await screen.findAllByTestId("journal-entry");
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveTextContent("Note");
    expect(rows[0]).toHaveTextContent("Read the annual report.");
    expect(within(rows[0]).queryByText(/SENT|FILLED/)).not.toBeInTheDocument();
    await waitFor(() => expect(rows[1]).toHaveTextContent("Bought Apple Inc. (AAPL)"));
    expect(rows[1]).toHaveTextContent("I believe in the company long-term");
    expect(within(rows[1]).getByText("FILLED")).toBeInTheDocument();
    expect(within(rows[1]).getByRole("img", { name: PRACTICE_BADGE_LABEL })).toBeInTheDocument();
    expect(rows[2]).toHaveTextContent("Sold Apple Inc. (AAPL)");
    expect(rows[2]).toHaveTextContent("I need the cash");
    expect(within(rows[2]).getByText("UNKNOWN")).toBeInTheDocument();
    expect(within(rows[2]).queryByRole("img", { name: PRACTICE_BADGE_LABEL })).toBeNull();
    expect(ipc.journalList).toHaveBeenCalledWith({});
    expect(unnamedControls()).toEqual([]);
  });

  it("filters by money", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findAllByTestId("journal-entry");
    vi.mocked(ipc.journalList).mockResolvedValue({ items: [TRADE] });
    await user.click(screen.getByRole("button", { name: "Practice" }));
    await waitFor(() => expect(ipc.journalList).toHaveBeenLastCalledWith({ money: "practice" }));
    await waitFor(() => expect(screen.getAllByTestId("journal-entry")).toHaveLength(1));
    vi.mocked(ipc.journalList).mockResolvedValue({ items: [REAL_SELL] });
    await user.click(screen.getByRole("button", { name: "Real" }));
    await waitFor(() => expect(ipc.journalList).toHaveBeenLastCalledWith({ money: "real" }));
    expect(screen.getByRole("button", { name: "Real" })).toHaveAttribute("aria-pressed", "true");
  });

  it("expands an entry: facts, coach note as plain text, figures, plan version", async () => {
    const user = userEvent.setup();
    renderPage();
    const rows = await screen.findAllByTestId("journal-entry");
    const toggle = within(rows[1]).getByRole("button", { expanded: false });
    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const details = within(rows[1]).getByRole("region");
    expect(details).toHaveTextContent("Your note: Steady company");
    expect(within(details).getByText("Fits your plan's limits.")).toBeInTheDocument();
    expect(
      within(details).getByText(
        "Apple Inc. (AAPL) is up 11% today. Buying after a big jump is called chasing.",
      ),
    ).toBeInTheDocument();
    expect(within(details).getByText("**Not** markup")).toBeInTheDocument();
    expect(details).toHaveTextContent("Price at the time: 210.14 · 2 shares · Amount: $422.40");
    expect(details).toHaveTextContent("Plan version 3");
    await user.click(toggle);
    expect(within(rows[1]).queryByRole("region")).not.toBeInTheDocument();
  });

  it("shows how the coach read the note of an 'Other' trade, when it did", async () => {
    const user = userEvent.setup();
    const other = { ...TRADE, reason: "other" as const, reasonNote: "A friend told me" };
    vi.mocked(ipc.journalList).mockResolvedValue({
      items: [
        { ...other, reasonTag: "recommended" },
        { ...other, id: "j-9" },
      ],
    });
    renderPage();
    const rows = await screen.findAllByTestId("journal-entry");
    for (const row of rows) await user.click(within(row).getByRole("button"));
    expect(
      within(rows[0]).getByText("The coach read your note as: Someone recommended it"),
    ).toBeInTheDocument();
    expect(within(rows[1]).getByText("Your note: A friend told me")).toBeInTheDocument();
    expect(within(rows[1]).queryByText(/The coach read/)).not.toBeInTheDocument();
  });

  it("saves a reflection with journal_update (outcomeNote only)", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.journalUpdate).mockResolvedValue({ ...TRADE, outcomeNote: "Held on." });
    renderPage();
    const rows = await screen.findAllByTestId("journal-entry");
    await user.click(within(rows[1]).getByRole("button", { expanded: false }));
    await user.type(within(rows[1]).getByLabelText("What happened next?"), "Held on.");
    await user.click(within(rows[1]).getByRole("button", { name: "Save" }));
    expect(ipc.journalUpdate).toHaveBeenCalledWith("j-2", { outcomeNote: "Held on." });
    expect(await within(rows[1]).findByText(JOURNAL_COPY.saved)).toBeInTheDocument();
  });

  it("shows Rust's field error when a reflection is refused", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.journalUpdate).mockRejectedValue({
      kind: "validation",
      message: "Check the note.",
      details: { outcomeNote: "Use 2,000 characters or fewer." },
    });
    renderPage();
    const rows = await screen.findAllByTestId("journal-entry");
    await user.click(within(rows[1]).getByRole("button", { expanded: false }));
    await user.type(within(rows[1]).getByLabelText("What happened next?"), "x");
    await user.click(within(rows[1]).getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Use 2,000 characters or fewer.")).toBeInTheDocument();
  });

  it("adds a note with journal_add for the current money", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.journalAdd).mockResolvedValue(NOTE);
    renderPage();
    await screen.findAllByTestId("journal-entry");
    await user.click(screen.getByRole("button", { name: "Add a note" }));
    await user.type(screen.getByLabelText(JOURNAL_COPY.noteField), "Plan review done.");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(ipc.journalAdd).toHaveBeenCalledWith({ money: "practice", note: "Plan review done." });
    expect(await screen.findByText(JOURNAL_COPY.noteAdded)).toBeInTheDocument();
    expect(screen.queryByLabelText(JOURNAL_COPY.noteField)).not.toBeInTheDocument();
  });

  it("shows Rust's note error", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.journalAdd).mockRejectedValue({
      kind: "validation",
      message: "Check the note.",
      details: { note: "Write a note first." },
    });
    renderPage();
    await screen.findAllByTestId("journal-entry");
    await user.click(screen.getByRole("button", { name: "Add a note" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("Write a note first.")).toBeInTheDocument();
  });

  it("pages with the last page's token", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.journalList)
      .mockResolvedValueOnce({ items: [TRADE], nextPageToken: "j-2" })
      .mockResolvedValueOnce({ items: [REAL_SELL] });
    renderPage();
    await screen.findAllByTestId("journal-entry");
    await user.click(screen.getByRole("button", { name: JOURNAL_COPY.more }));
    await waitFor(() => expect(screen.getAllByTestId("journal-entry")).toHaveLength(2));
    expect(ipc.journalList).toHaveBeenLastCalledWith({ pageToken: "j-2" });
    expect(screen.queryByRole("button", { name: JOURNAL_COPY.more })).not.toBeInTheDocument();
  });

  it("empty and error states", async () => {
    vi.mocked(ipc.journalList).mockResolvedValue({ items: [] });
    const { unmount } = renderPage();
    expect(await screen.findByText(JOURNAL_COPY.empty)).toBeInTheDocument();
    unmount();
    vi.mocked(ipc.journalList).mockRejectedValue({ kind: "internal", message: "Disk error." });
    renderPage();
    expect(await screen.findByRole("alert")).toHaveTextContent("Disk error.");
  });
});
