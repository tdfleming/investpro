import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Research, ResearchKind } from "../../lib/types";
import { ResearchPage } from "./ResearchPage";
import {
  AAPL_ID,
  analysts,
  events,
  fundamentals,
  instrument,
  news,
  period,
  transcript,
} from "./testData";
import { unnamedControls } from "../../test/a11y";

vi.mock("../../lib/ipc", () => ({
  getInstrument: vi.fn(),
  getResearch: vi.fn(),
  getNews: vi.fn(),
  openNewsLink: vi.fn(() => Promise.resolve()),
  searchInstruments: vi.fn(() => Promise.resolve([])),
}));

const getInstrument = vi.mocked(ipc.getInstrument);
// `getResearch` is generic per kind; the tests drive it through one non-generic signature.
const getResearch = ipc.getResearch as unknown as Mock<
  (id: string, kind: ResearchKind, token?: string) => Promise<Research>
>;
const getNews = vi.mocked(ipc.getNews);

/** Default answers per kind; a test can override one kind. */
function answer(overrides: Partial<Record<ResearchKind, Research>> = {}) {
  const base: Record<ResearchKind, Research> = {
    fundamentals: { kind: "fundamentals", data: fundamentals },
    income: {
      kind: "income",
      data: {
        items: [period(), period({ period: "Q4", year: 2024, filing_date: "2025-01-31" })],
        nextPageToken: "tok-2",
      },
    },
    balance: {
      kind: "balance",
      data: {
        items: [
          period({
            values: {
              total_assets: "352583000000",
              total_liabilities: "308258000000",
              net_debt: "76323000000",
            },
          }),
        ],
      },
    },
    cashflow: {
      kind: "cashflow",
      data: {
        items: [
          period({
            values: {
              capital_expenditure: "-2600000000",
              free_cash_flow: "25800000000",
              brand_new_line: "1000",
            },
          }),
        ],
      },
    },
    analysts: { kind: "analysts", data: analysts },
    transcripts: { kind: "transcripts", data: { items: [transcript()], nextPageToken: "t-2" } },
    events: { kind: "events", data: events },
  };
  getResearch.mockImplementation((_id, kind, token) => {
    if (kind === "income" && token === "tok-2") {
      return Promise.resolve({
        kind: "income",
        data: { items: [period({ period: "Q3", year: 2024 })] },
      });
    }
    if (kind === "transcripts" && token === "t-2") {
      return Promise.resolve({
        kind: "transcripts",
        data: { items: [transcript({ period: "Q2", date: "2025-05-01", content: "Older call" })] },
      });
    }
    return Promise.resolve(overrides[kind] ?? base[kind]);
  });
}

function Location() {
  const loc = useLocation();
  return <p data-testid="location">{loc.pathname + loc.search}</p>;
}

function renderAt(path: string) {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/research" element={<ResearchPage />} />
          <Route path="/research/:id" element={<ResearchPage />} />
        </Routes>
        <Location />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

async function openTab(name: string) {
  const user = userEvent.setup();
  const tabs = await screen.findByRole("tablist", { name: "Research" });
  await user.click(within(tabs).getByRole("tab", { name }));
  return user;
}

describe("ResearchPage", () => {
  beforeEach(() => {
    getInstrument.mockReset().mockResolvedValue(instrument());
    getResearch.mockReset();
    getNews.mockReset().mockResolvedValue({ items: [news()] });
    vi.mocked(ipc.openNewsLink).mockReset().mockResolvedValue(undefined);
    answer();
  });

  it("asks for a symbol at /research", () => {
    renderAt("/research");
    expect(screen.getByRole("heading", { level: 1, name: "Research" })).toBeInTheDocument();
    expect(
      screen.getByRole("combobox", { name: "Search symbols for research" }),
    ).toBeInTheDocument();
    expect(getResearch).not.toHaveBeenCalled();
  });

  it("shows all eight tabs and Fundamentals first", async () => {
    renderAt(`/research/${AAPL_ID}`);
    expect(
      await screen.findByRole("heading", { level: 1, name: "AAPL research" }),
    ).toBeInTheDocument();
    const tabs = screen.getByRole("tablist", { name: "Research" });
    expect(
      within(tabs)
        .getAllByRole("tab")
        .map((t) => t.textContent),
    ).toEqual([
      "Fundamentals",
      "Income statement",
      "Balance sheet",
      "Cash flow",
      "Analysts",
      "Transcripts",
      "Events",
      "News",
    ]);
    expect(within(tabs).getByRole("tab", { name: "Fundamentals" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(await screen.findByText("$2.80T")).toBeInTheDocument();
    expect(screen.getByText("30.50")).toBeInTheDocument(); // P/E
    expect(screen.getByText("0.50%")).toBeInTheDocument(); // ratio → percent, unsigned
    expect(screen.getByText("$165.00 – $230.00")).toBeInTheDocument();
    expect(screen.getByText("76.00M")).toBeInTheDocument();
    expect(screen.getByText(/designs, manufactures/)).toBeInTheDocument();
    expect(getResearch).toHaveBeenCalledWith(AAPL_ID, "fundamentals");
  });

  it("resolves a ticker URL and always asks for research by UUID", async () => {
    renderAt("/research/AAPL");
    expect(await screen.findByText("$2.80T")).toBeInTheDocument();
    expect(getInstrument).toHaveBeenCalledWith("AAPL");
    expect(getResearch).toHaveBeenCalledWith(AAPL_ID, "fundamentals");
  });

  it("renders the income statement with periods as right-aligned columns and pages older ones", async () => {
    renderAt(`/research/${AAPL_ID}`);
    const user = await openTab("Income statement");
    const table = await screen.findByRole("table", {
      name: "Income statement by period, amounts in USD",
    });
    const headers = within(table)
      .getAllByRole("columnheader")
      .map((h) => h.textContent);
    expect(headers).toEqual(["Line item", "Q1 2025", "Q4 2024"]);
    const revenue = within(table).getByRole("row", { name: /^Revenue/ });
    const cells = within(revenue).getAllByRole("cell");
    expect(cells[1]).toHaveTextContent("$94.93B");
    expect(cells[1].className).toContain("text-right");
    expect(cells[1].className).toContain("font-num");
    expect(within(table).getByRole("row", { name: /^EPS \(diluted\)/ })).toHaveTextContent("$1.38");
    // Lines with no value in any period are left out.
    expect(within(table).queryByRole("row", { name: /^EBITDA/ })).not.toBeInTheDocument();
    expect(screen.getByTestId("location")).toHaveTextContent(`/research/${AAPL_ID}?tab=income`);

    await user.click(screen.getByRole("button", { name: "Show older periods" }));
    expect(await within(table).findByRole("columnheader", { name: "Q3 2024" })).toBeInTheDocument();
    expect(getResearch).toHaveBeenCalledWith(AAPL_ID, "income", "tok-2");
    expect(screen.queryByRole("button", { name: "Show older periods" })).not.toBeInTheDocument();
  });

  it("renders the balance sheet and cash flow, including unknown line items", async () => {
    renderAt(`/research/${AAPL_ID}?tab=balance`);
    const balance = await screen.findByRole("table", {
      name: "Balance sheet by period, amounts in USD",
    });
    expect(within(balance).getByRole("row", { name: /^Total assets/ })).toHaveTextContent(
      "$352.58B",
    );
    await openTab("Cash flow");
    const cash = await screen.findByRole("table", { name: "Cash flow by period, amounts in USD" });
    expect(within(cash).getByRole("row", { name: /^Capital expenditure/ })).toHaveTextContent(
      "−$2.60B",
    );
    expect(within(cash).getByRole("row", { name: /^Brand new line/ })).toHaveTextContent(
      "$1,000.00",
    );
  });

  it("renders analysts, transcripts and events", async () => {
    renderAt(`/research/${AAPL_ID}?tab=analysts`);
    const consensus = (await screen.findByText("Consensus")).parentElement;
    expect(consensus).toHaveTextContent("ConsensusBuyas of 2025-10-01 · 42 analysts");
    const recs = screen.getByRole("list", { name: "Analyst recommendations" });
    expect(
      within(recs)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["Strong buy18", "Buy20", "Hold3", "Sell1", "Strong sell0"]);
    expect(screen.getByText("$240.00")).toBeInTheDocument();

    const user = await openTab("Transcripts");
    expect(await screen.findByText("Q3 2025 earnings call")).toBeInTheDocument();
    expect(screen.getByText(/welcome to the Apple Q3 2025 earnings call/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Load older transcript" }));
    expect(await screen.findByText("Q2 2025 earnings call")).toBeInTheDocument();
    expect(getResearch).toHaveBeenCalledWith(AAPL_ID, "transcripts", "t-2");

    await openTab("Events");
    const earnings = await screen.findByRole("table", { name: "Earnings" });
    expect(within(earnings).getByText("After close")).toBeInTheDocument();
    expect(within(earnings).getByText("+2.50%")).toBeInTheDocument();
    expect(within(earnings).getByText("$94.93B")).toBeInTheDocument();
    expect(
      within(screen.getByRole("table", { name: "Dividends" })).getByText("0.44%"),
    ).toBeInTheDocument();
    expect(
      within(screen.getByRole("table", { name: "Splits" })).getByText("4-for-1"),
    ).toBeInTheDocument();
    expect(screen.queryByRole("table", { name: "IPOs" })).not.toBeInTheDocument();
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it("shows news for the instrument and opens links through Rust", async () => {
    renderAt(`/research/${AAPL_ID}?tab=news`);
    const link = await screen.findByRole("button", {
      name: "Apple announces new hardware lineup (Reuters, opens in your browser)",
    });
    expect(getNews).toHaveBeenCalledWith({ instrumentIds: [AAPL_ID] });
    await userEvent.setup().click(link);
    expect(ipc.openNewsLink).toHaveBeenCalledWith("https://example.com/news/1");
  });

  it("shows empty states when ClearStreet has nothing", async () => {
    answer({
      fundamentals: { kind: "fundamentals", data: null },
      income: { kind: "income", data: { items: [] } },
      analysts: { kind: "analysts", data: null },
      transcripts: { kind: "transcripts", data: { items: [] } },
      events: { kind: "events", data: { ...events, earnings: [], dividends: [], splits: [] } },
    });
    getNews.mockResolvedValue({ items: [] });
    renderAt(`/research/${AAPL_ID}`);
    expect(
      await screen.findByText("ClearStreet has no fundamentals for this instrument."),
    ).toBeInTheDocument();
    await openTab("Income statement");
    expect(
      await screen.findByText("ClearStreet has no income statement data for this instrument."),
    ).toBeInTheDocument();
    await openTab("Analysts");
    expect(await screen.findByText("No analyst coverage for this instrument.")).toBeInTheDocument();
    await openTab("Transcripts");
    expect(
      await screen.findByText("No earnings call transcripts for this instrument."),
    ).toBeInTheDocument();
    await openTab("Events");
    expect(
      await screen.findByText("No corporate events in the past year or the next 60 days."),
    ).toBeInTheDocument();
    await openTab("News");
    expect(await screen.findByText("No news for this instrument yet.")).toBeInTheDocument();
  });

  it("shows the error with request ID and retries", async () => {
    getResearch.mockRejectedValueOnce({
      kind: "rate_limited",
      message: "ClearStreet is rate limiting requests. Wait a moment, then try again.",
      requestId: "rid-429",
    });
    renderAt(`/research/${AAPL_ID}`);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("rate limiting");
    expect(alert).toHaveTextContent("rid-429");
    await userEvent.setup().click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("$2.80T")).toBeInTheDocument();
  });

  it("moves between tabs with the arrow keys", async () => {
    renderAt(`/research/${AAPL_ID}`);
    const user = userEvent.setup();
    const first = await screen.findByRole("tab", { name: "Fundamentals" });
    first.focus();
    await user.keyboard("{ArrowRight}");
    const income = screen.getByRole("tab", { name: "Income statement" });
    expect(income).toHaveFocus();
    expect(income).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: "News" })).toHaveFocus();
    expect(screen.getByTestId("location")).toHaveTextContent("?tab=news");
  });
});
