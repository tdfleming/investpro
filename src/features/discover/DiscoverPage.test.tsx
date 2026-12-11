// N5-03: Discover (UI_SPEC §10.4). Nothing runs until the user says so, the "why" lines say
// what really runs, and "Fits" is only claimed when everything behind it is known.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Link, MemoryRouter, Route, Routes, useParams } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type {
  CoachProposalOf,
  Position,
  ScreenerCatalog,
  ScreenerColumn,
  ScreenerFilter,
} from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { clearCoachConversation } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { GUIDED_PRACTICE, NEW, ON } from "../coach/testUtils";
import { catalogInfo } from "../screener/model";
import { CATALOG } from "../screener/testData";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { DISCOVER_COPY } from "./copy";
import { DiscoverPage } from "./DiscoverPage";
import { byFitThenValue, fitOf, type FitInputs } from "./fit";
import { starterIdeas } from "./ideas";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(() => Promise.resolve(() => {})) }));
vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachNlScreener: vi.fn(),
  coachCancel: vi.fn(),
  getScreenerCatalog: vi.fn(),
  runScreener: vi.fn(),
  searchInstruments: vi.fn(),
  setQuoteSubscriptions: vi.fn(),
  guidedBroadFunds: vi.fn(),
  guidedInstrumentFit: vi.fn(),
  planGet: vi.fn(),
  getBalances: vi.fn(),
  getPositions: vi.fn(),
  paperGetAccount: vi.fn(),
  paperGetPositions: vi.fn(),
}));

/** The test catalog plus the fields and operator the ideas use. `extra`: STRING or DECIMAL. */
function catalog(extra: Record<string, "STRING" | "DECIMAL">): ScreenerCatalog {
  const names = Object.keys(extra);
  return {
    ...CATALOG,
    fields: {
      name: [...CATALOG.fields.name, ...names],
      display_name: [...CATALOG.fields.display_name, ...names],
      description: [...CATALOG.fields.description, ...names.map(() => "")],
      // Kinds 0 and 1 of the test catalog: text and a plain decimal.
      kind: [...CATALOG.fields.kind, ...names.map((n) => (extra[n] === "STRING" ? 0 : 1))],
    },
    operators_by_value_type: {
      ...CATALOG.operators_by_value_type,
      DECIMAL: ["GREATER_THAN", "LESS_THAN"],
    },
  };
}
const FULL = catalog({ name: "STRING", beta: "DECIMAL", dividend_yield: "DECIMAL" });
/** What the API spec documents: no dividend field. */
const DOCUMENTED = catalog({ name: "STRING", beta: "DECIMAL" });

const VTI = { symbol: "VTI", instrumentId: "i-vti", name: "Vanguard Total", whatItIs: "US stocks" };

const col = (name: string, value: string | null): ScreenerColumn => ({
  name,
  field: { name },
  value,
});
const row = (symbol: string, sector: string | null, price: string, cap: string) => [
  col("instrument_id", `i-${symbol.toLowerCase()}`),
  col("symbol", symbol),
  col("name", `${symbol} Inc.`),
  col("sector", sector),
  col("price", price),
  col("market_cap", cap),
];

const PLAN = {
  accepted: { limits: { positionLimitPct: "10" } },
  draft: null,
} as unknown as Awaited<ReturnType<typeof ipc.planGet>>;
const position = (symbol: string, value: string, o: Partial<Position> = {}) =>
  ({
    instrument_id: `i-${symbol.toLowerCase()}`,
    symbol,
    instrument_type: "COMMON_STOCK",
    position_type: "LONG",
    market_value: value,
    ...o,
  }) as Position;

const PROFIT: ScreenerFilter = {
  left: { name: "earnings_per_share", period: "TRAILING_TWELVE_MONTHS" },
  op: { name: "GREATER_THAN" },
  right: [{ value: "0" }],
};
const TECH: ScreenerFilter = {
  left: { name: "sector" },
  op: { name: "EQUAL" },
  right: [{ value: "Technology" }],
};
const PROPOSAL: CoachProposalOf<"screener"> = {
  kind: "screener",
  proposalId: "prop-1",
  request: { filters: [PROFIT, TECH] },
  plainFilters: ["Made a profit in the last 12 months", "In the technology sector"],
  dropped: ["pays a dividend"],
};

function Company() {
  return <h1>Company {useParams().id}</h1>;
}

function renderPage() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={["/discover"]}>
        <Link to="/discover">go discover</Link>
        <Routes>
          <Route path="/discover" element={<DiscoverPage />} />
          <Route path="/instrument/:id" element={<Company />} />
          <Route path="/coach/consent" element={<h1>Consent page</h1>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const see = (title: string) =>
  screen.findByRole("button", { name: DISCOVER_COPY.seeListOf(title) });
const card = (title: string) => screen.findByRole("region", { name: title });

describe("DiscoverPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipc.coachStatus).mockReset().mockResolvedValue(ON);
    vi.mocked(ipc.coachNlScreener).mockReset().mockResolvedValue(PROPOSAL);
    vi.mocked(ipc.getScreenerCatalog).mockReset().mockResolvedValue(FULL);
    vi.mocked(ipc.runScreener)
      .mockReset()
      .mockResolvedValue({
        rows: [
          row("AAPL", "Technology", "210.12", "3150000000000"),
          row("MSFT", "Technology", "400.5", "3000000000000"),
          row("KO", "Consumer", "70", "300000000000"),
        ],
        totalItems: 120,
      });
    vi.mocked(ipc.setQuoteSubscriptions).mockResolvedValue(undefined);
    vi.mocked(ipc.searchInstruments).mockResolvedValue([]);
    vi.mocked(ipc.guidedBroadFunds).mockReset().mockResolvedValue([VTI]);
    vi.mocked(ipc.planGet).mockReset().mockResolvedValue(PLAN);
    vi.mocked(ipc.getBalances)
      .mockReset()
      .mockResolvedValue({ equity: "20000" } as Awaited<ReturnType<typeof ipc.getBalances>>);
    vi.mocked(ipc.getPositions)
      .mockReset()
      .mockResolvedValue([position("AAPL", "1500")]);
    useModeStore.getState().setState({ ...GUIDED_PRACTICE, money: "real" });
    useSessionStore.getState().setSession({
      state: "connected",
      host: "mock",
      build: "mock",
      accountIds: [1],
      selectedAccountId: 1,
    });
    act(() => clearCoachConversation());
  });

  it("shows the ideas and runs nothing by itself", async () => {
    renderPage();
    expect(screen.getByRole("heading", { level: 1, name: "Discover" })).toBeInTheDocument();
    expect(screen.getByText(DISCOVER_COPY.lead)).toBeInTheDocument();
    const dividend = await card("Dividend payers");
    for (const line of ["Pays a dividend", "Profitable for the last 12 months", "Large company"]) {
      expect(within(dividend).getByText(line)).toBeInTheDocument();
    }
    const steady = await card("Large, steady companies");
    for (const line of [
      "Market value over $10 billion",
      "Profitable",
      "Lower price swings than the market",
    ]) {
      expect(within(steady).getByText(line)).toBeInTheDocument();
    }
    expect(screen.getByRole("combobox", { name: "Type a company you use" })).toBeInTheDocument();
    await screen.findByLabelText(DISCOVER_COPY.wordsLabel);
    expect(unnamedControls()).toEqual([]);
    act(() => void window.dispatchEvent(new Event("focus")));
    expect(ipc.runScreener).not.toHaveBeenCalled();
    expect(ipc.coachNlScreener).not.toHaveBeenCalled();
  });

  it("an idea runs exactly the filters it lists, and rows say how they fit", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await see("Dividend payers"));
    const results = await screen.findByTestId("discover-results");
    expect(within(results).getByText("Dividend payers", { selector: "[tabindex]" })).toHaveFocus();
    const table = await within(results).findByRole("table");
    expect(ipc.runScreener).toHaveBeenCalledTimes(1);
    expect(ipc.runScreener).toHaveBeenCalledWith({
      filters: [
        {
          left: { name: "dividend_yield" },
          op: { name: "GREATER_THAN" },
          right: [{ value: "0" }],
        },
        PROFIT,
        {
          left: { name: "market_cap" },
          op: { name: "GREATER_THAN" },
          right: [{ value: "10000000000" }],
        },
      ],
      sorts: [{ field: { name: "market_cap" }, direction: "DESC" }],
      columns: [
        { name: "symbol" },
        { name: "name" },
        { name: "sector" },
        { name: "price" },
        { name: "market_cap" },
      ],
      page_size: 50,
    });
    // AAPL: (1,500 + 1,000) / 20,000 = 12.5% is over 10%, so it goes last.
    await waitFor(() =>
      expect(within(table).getAllByRole("row")[1]).toHaveTextContent(
        /MSFT Inc\.MSFTSingle company · Technology400\.50.*Fits/,
      ),
    );
    const rows = within(table).getAllByRole("row");
    expect(rows[2]).toHaveTextContent(/KO Inc\..*Fits/);
    expect(rows[3]).toHaveTextContent(/AAPL Inc\..*Would be over your limit at \$1,000/);
    expect(within(results).getByText("Showing 3 of 120.")).toBeInTheDocument();
    expect(within(results).getByText(DISCOVER_COPY.footer)).toBeInTheDocument();
    expect(ipc.guidedInstrumentFit).not.toHaveBeenCalled();

    // Row → company page; Back finds the same list without running it again.
    await user.click(within(rows[1]).getByText("MSFT"));
    expect(screen.getByRole("heading", { name: "Company i-msft" })).toBeInTheDocument();
    await user.click(screen.getByRole("link", { name: "go discover" }));
    expect(await screen.findByText("MSFT Inc.")).toBeInTheDocument();
    expect(ipc.runScreener).toHaveBeenCalledTimes(1);
  });

  it("a field ClearStreet doesn't have: the card stops promising it, and it isn't sent", async () => {
    vi.mocked(ipc.getScreenerCatalog).mockResolvedValue(DOCUMENTED);
    const user = userEvent.setup();
    renderPage();
    const idea = await card("Large, profitable companies");
    expect(within(idea).queryByText("Pays a dividend")).not.toBeInTheDocument();
    expect(within(idea).getByText(/can't check for dividends/)).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Dividend payers" })).not.toBeInTheDocument();
    await user.click(await see("Large, profitable companies"));
    await waitFor(() => expect(ipc.runScreener).toHaveBeenCalledTimes(1));
    const names = vi.mocked(ipc.runScreener).mock.calls[0][0].filters?.map((f) => f.left.name);
    expect(names).toEqual(["earnings_per_share", "market_cap"]);
  });

  it("no usable filter at all: the idea can't run", () => {
    const bare = catalogInfo({ ...FULL, operators_by_value_type: {} });
    for (const idea of starterIdeas(bare)) expect(idea.filters).toEqual([]);
  });

  it("a catalog error leaves the broad funds and the company search", async () => {
    vi.mocked(ipc.getScreenerCatalog).mockRejectedValue({ kind: "network", message: "Offline." });
    const user = userEvent.setup();
    renderPage();
    expect(await screen.findByText("Offline.")).toBeInTheDocument();
    await user.click(await see(DISCOVER_COPY.funds));
    const results = await screen.findByTestId("discover-results");
    expect(await within(results).findByText("Vanguard Total")).toBeInTheDocument();
    expect(within(results).getByText("Broad fund: US stocks")).toBeInTheDocument();
    expect(await within(results).findByText("Fits")).toBeInTheDocument();
    expect(ipc.runScreener).not.toHaveBeenCalled();
  });

  it("a fund ClearStreet couldn't find is left out, and the page says so", async () => {
    vi.mocked(ipc.guidedBroadFunds).mockResolvedValue([
      VTI,
      { ...VTI, symbol: "BND", name: "Vanguard Bonds", instrumentId: null },
    ]);
    const user = userEvent.setup();
    renderPage();
    await user.click(await see(DISCOVER_COPY.funds));
    expect(await screen.findByText(DISCOVER_COPY.fundsPartial)).toBeInTheDocument();
    expect(screen.queryByText("Vanguard Bonds")).not.toBeInTheDocument();
  });

  it("in your own words: shows the reading and the dropped parts, then runs on request", async () => {
    const user = userEvent.setup();
    renderPage();
    const input = await screen.findByLabelText(DISCOVER_COPY.wordsLabel);
    expect(input).toHaveAttribute("placeholder", DISCOVER_COPY.wordsPlaceholder);
    await user.type(input, "profitable tech{Enter}");
    expect(ipc.coachNlScreener).toHaveBeenCalledWith("profitable tech");
    const suggestion = await card("SUGGESTED SEARCH");
    expect(within(suggestion).getByText("Here's how the coach read that:")).toBeInTheDocument();
    for (const line of PROPOSAL.plainFilters) {
      expect(within(suggestion).getByText(line)).toBeInTheDocument();
    }
    const dropped = within(suggestion)
      .getByText("These parts couldn't be used:")
      .closest("[data-tone]");
    expect(dropped).toHaveAttribute("data-tone", "live");
    expect(dropped).toHaveTextContent("pays a dividend");
    expect(within(suggestion).getByText(COACH_COPY.disclaimer)).toBeInTheDocument();
    expect(ipc.runScreener).not.toHaveBeenCalled();

    await user.click(within(suggestion).getByRole("button", { name: "Change filters" }));
    await user.click(
      within(suggestion).getByRole("button", { name: "Remove: In the technology sector" }),
    );
    expect(ipc.runScreener).not.toHaveBeenCalled();
    await user.click(within(suggestion).getByRole("button", { name: "Run search" }));
    await waitFor(() => expect(ipc.runScreener).toHaveBeenCalledTimes(1));
    expect(vi.mocked(ipc.runScreener).mock.calls[0][0].filters).toEqual([PROFIT]);
    expect(screen.queryByRole("region", { name: "SUGGESTED SEARCH" })).not.toBeInTheDocument();
    expect(ipc.coachNlScreener).toHaveBeenCalledTimes(1);
  });

  it("with every filter removed there is nothing to run", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.type(await screen.findByLabelText(DISCOVER_COPY.wordsLabel), "x{Enter}");
    const suggestion = await card("SUGGESTED SEARCH");
    await user.click(within(suggestion).getByRole("button", { name: "Change filters" }));
    for (const line of PROPOSAL.plainFilters) {
      await user.click(within(suggestion).getByRole("button", { name: `Remove: ${line}` }));
    }
    expect(within(suggestion).getByText(DISCOVER_COPY.noFilters)).toBeInTheDocument();
    expect(within(suggestion).getByRole("button", { name: "Run search" })).toBeDisabled();
  });

  it("results: Run search comes back only after a filter was removed", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await see("Large, steady companies"));
    const results = await screen.findByTestId("discover-results");
    expect(within(results).queryByRole("button", { name: "Run search" })).not.toBeInTheDocument();
    await user.click(within(results).getByRole("button", { name: "Change filters" }));
    await user.click(within(results).getByRole("button", { name: "Remove: Profitable" }));
    await waitFor(() => expect(ipc.runScreener).toHaveBeenCalledTimes(1));
    await user.click(within(results).getByRole("button", { name: "Run search" }));
    await waitFor(() => expect(ipc.runScreener).toHaveBeenCalledTimes(2));
    const names = vi.mocked(ipc.runScreener).mock.calls[1][0].filters?.map((f) => f.left.name);
    expect(names).toEqual(["beta", "market_cap"]);
  });

  it("coach off: the way to set it up, and the rest works", async () => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    const user = userEvent.setup();
    renderPage();
    expect(await screen.findByText(DISCOVER_COPY.wordsOff)).toBeInTheDocument();
    expect(screen.queryByLabelText(DISCOVER_COPY.wordsLabel)).not.toBeInTheDocument();
    await user.click(await see("Dividend payers"));
    expect(await screen.findByText("MSFT Inc.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: COACH_COPY.setUp }));
    expect(screen.getByText("Consent page")).toBeInTheDocument();
  });

  it("coach and screener errors show once, with no retry", async () => {
    vi.mocked(ipc.coachNlScreener).mockRejectedValue({ kind: "server", message: "Coach down." });
    vi.mocked(ipc.runScreener).mockRejectedValue({ kind: "validation", message: "Bad filter." });
    const user = userEvent.setup();
    renderPage();
    await user.type(await screen.findByLabelText(DISCOVER_COPY.wordsLabel), "x{Enter}");
    expect(await screen.findByText("Coach down.")).toBeInTheDocument();
    expect(ipc.coachNlScreener).toHaveBeenCalledTimes(1);
    await user.click(await see("Dividend payers"));
    expect(await screen.findByText("Bad filter.")).toBeInTheDocument();
    expect(ipc.runScreener).toHaveBeenCalledTimes(1);
  });

  it("no matches", async () => {
    vi.mocked(ipc.runScreener).mockResolvedValue({ rows: [], totalItems: 0 });
    const user = userEvent.setup();
    renderPage();
    await user.click(await see("Dividend payers"));
    expect(await screen.findByText(DISCOVER_COPY.noMatches)).toBeInTheDocument();
  });

  it("never claims a fit while the portfolio value is unknown", async () => {
    vi.mocked(ipc.getBalances).mockRejectedValue({ kind: "network", message: "down" });
    const user = userEvent.setup();
    renderPage();
    await user.click(await see("Dividend payers"));
    await screen.findByText("AAPL Inc.");
    expect(await screen.findAllByText("Single company")).toHaveLength(3);
    expect(screen.queryByText("Fits")).not.toBeInTheDocument();
    expect(screen.queryByText(/Would be over/)).not.toBeInTheDocument();
  });

  it("an account, money or mode change drops the list and the suggestion", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.type(await screen.findByLabelText(DISCOVER_COPY.wordsLabel), "x{Enter}");
    await card("SUGGESTED SEARCH");
    await user.click(await see("Dividend payers"));
    await screen.findByTestId("discover-results");
    act(() => clearCoachConversation());
    expect(screen.queryByTestId("discover-results")).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "SUGGESTED SEARCH" })).not.toBeInTheDocument();
  });
});

describe("fitOf", () => {
  const known: FitInputs = {
    held: [],
    equity: "10000",
    unpriced: false,
    funds: [VTI],
    planLimitPct: "10",
  };
  const aapl = { instrumentId: "i-aapl", symbol: "AAPL", company: true };
  const vti = { instrumentId: "i-vti", symbol: "VTI", company: false };

  it("uses the over-limit rule: exactly the limit still fits", () => {
    expect(fitOf(aapl, known)).toBe("fits");
    expect(fitOf(aapl, { ...known, equity: "9999" })).toBe("over");
    expect(fitOf(aapl, { ...known, held: [position("AAPL", "0.01")] })).toBe("over"); // 10.0001%
    expect(fitOf(aapl, { ...known, held: [position("MSFT", "5000")] })).toBe("fits");
  });

  it("broad funds have no company limit", () => {
    expect(fitOf(vti, { ...known, equity: "100" })).toBe("fits");
  });

  it("claims nothing when something is unknown", () => {
    for (const unknown of [
      { held: undefined },
      { equity: undefined },
      { equity: "0" },
      { equity: "-5" },
      { equity: "" },
      { unpriced: true },
      { planLimitPct: undefined },
      { held: [position("AAPL", "")] },
    ] satisfies Partial<FitInputs>[]) {
      expect(fitOf(aapl, { ...known, ...unknown })).toBe("single");
    }
    expect(fitOf(vti, { ...known, equity: undefined })).toBe("broad");
    expect(fitOf(aapl, { ...known, funds: undefined })).toBe("unknown");
    expect(fitOf({ ...aapl, company: false }, { ...known, equity: undefined })).toBe("unknown");
  });

  it("without a plan: the default limit can be over, but nothing 'fits' a plan", () => {
    expect(fitOf(aapl, { ...known, planLimitPct: null })).toBe("single");
    expect(fitOf(vti, { ...known, planLimitPct: null })).toBe("broad");
    expect(fitOf(aapl, { ...known, planLimitPct: null, equity: "5000" })).toBe("over");
  });

  it("sorts by fit, then market value, unknown values last", () => {
    const list = [
      { id: "over-big", fit: "over" as const, marketCap: "900" },
      { id: "fits-none", fit: "fits" as const, marketCap: null },
      { id: "fits-small", fit: "fits" as const, marketCap: "9" },
      { id: "single", fit: "single" as const, marketCap: "5000" },
      { id: "fits-big", fit: "fits" as const, marketCap: "1000" },
    ];
    expect([...list].sort(byFitThenValue).map((x) => x.id)).toEqual([
      "fits-big",
      "fits-small",
      "fits-none",
      "single",
      "over-big",
    ]);
  });
});
