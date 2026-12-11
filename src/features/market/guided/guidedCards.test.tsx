// N4-05: the Guided company page cards (UI_SPEC §10.5). A summary costs the user money, so
// most of this is about when `coach_company_summary` is not called.
import { QueryClientProvider, focusManager, onlineManager } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../../lib/ipc";
import { createQueryClient } from "../../../lib/queryClient";
import type { Instrument, InstrumentFit } from "../../../lib/types";
import { COACH_COPY } from "../../coach/copy";
import {
  GUIDED_PRACTICE,
  GUIDED_REAL,
  INST,
  NEW,
  ON,
  answer,
  appError,
  deferred,
} from "../../coach/testUtils";
import { useModeStore } from "../../shell/modeStore";
import { useSessionStore } from "../../shell/sessionStore";
import { AnalystTarget } from "./AnalystTarget";
import { PlainEnglishCard } from "./PlainEnglishCard";
import { PlanFitCard } from "./PlanFitCard";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: Listener) => {
    listeners.set(name, cb);
    return Promise.resolve(() => listeners.delete(name));
  }),
}));

vi.mock("../../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachCompanySummary: vi.fn(),
  getResearch: vi.fn(),
  guidedBroadFunds: vi.fn(),
  guidedInstrumentFit: vi.fn(),
}));

const inst = { id: INST, symbol: "AAPL", name: "Apple Inc." } as Instrument;
const summary = (text = "### What it does\nMakes phones [[c:c1]].") =>
  answer({ route: "company_summary", text });

function research(description: string | null) {
  vi.mocked(ipc.getResearch).mockResolvedValue({
    kind: "fundamentals",
    data: { description },
  } as Awaited<ReturnType<typeof ipc.getResearch>>);
}

function connect(accountId: number) {
  useSessionStore.setState({
    session: {
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [1, 2],
      selectedAccountId: accountId,
    },
  });
}

beforeEach(() => {
  vi.resetAllMocks();
  listeners.clear();
  vi.mocked(ipc.coachStatus).mockResolvedValue(ON);
  vi.mocked(ipc.coachCompanySummary).mockResolvedValue(summary());
  vi.mocked(ipc.guidedBroadFunds).mockResolvedValue([]);
  research("Apple designs phones.");
  useModeStore.getState().reset();
  useModeStore.getState().setState(GUIDED_REAL);
  connect(1);
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 20)));

describe("In plain English", () => {
  function renderCard(client = createQueryClient()) {
    const ui = (shown = true) => (
      <QueryClientProvider client={client}>
        <MemoryRouter>{shown && <PlainEnglishCard inst={inst} />}</MemoryRouter>
      </QueryClientProvider>
    );
    const view = render(ui());
    return { client, show: (shown: boolean) => view.rerender(ui(shown)) };
  }

  it("opening the page asks once; shows citations, date, disclaimer and not-a-recommendation", async () => {
    renderCard();
    expect(await screen.findByText(COACH_COPY.companyLoading)).toBeInTheDocument();
    expect(await screen.findByRole("heading", { name: "What it does" })).toBeInTheDocument();
    expect(ipc.coachCompanySummary).toHaveBeenCalledExactlyOnceWith(INST);
    const card = screen.getByTestId("plain-english");
    expect(within(card).getByText("Holdings · 2026-12-10")).toBeInTheDocument();
    expect(within(card).getByText("Prepared Dec 10, 2026 ·")).toBeInTheDocument();
    expect(card).toHaveTextContent("Not a recommendation to buy or sell.");
    expect(ipc.getResearch).not.toHaveBeenCalled();
  });

  it("never asks again on focus, reconnect, coming back, or 'refetch everything'", async () => {
    const { client, show } = renderCard();
    await screen.findByRole("heading", { name: "What it does" });
    await act(async () => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
      onlineManager.setOnline(false);
      onlineManager.setOnline(true);
      // What an account switch does (AccountPicker).
      await client.invalidateQueries();
    });
    focusManager.setFocused(undefined);
    show(false);
    show(true);
    await settle();
    expect(screen.getByRole("heading", { name: "What it does" })).toBeInTheDocument();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(1);
  });

  it("is the same for every account and kind of money, so a switch doesn't pay again", async () => {
    renderCard();
    await screen.findByRole("heading", { name: "What it does" });
    act(() => {
      connect(2);
      useModeStore.getState().setState({ ...GUIDED_REAL, money: "practice", epoch: 2 });
    });
    await settle();
    expect(screen.getByRole("heading", { name: "What it does" })).toBeInTheDocument();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(1);
  });

  it("stopped by a switch: says so, and asks again only when told to", async () => {
    vi.mocked(ipc.coachCompanySummary).mockRejectedValueOnce(
      appError("cancelled_by_user", "Cancelled."),
    );
    renderCard();
    expect(await screen.findByRole("alert")).toHaveTextContent(COACH_COPY.companyStopped);
    expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled();
    await settle();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(1);
  });

  it("leaving while it is being written doesn't lose it or start another", async () => {
    const pending = deferred<ReturnType<typeof answer>>();
    vi.mocked(ipc.coachCompanySummary).mockReturnValueOnce(pending.promise);
    const { show } = renderCard();
    await screen.findByText(COACH_COPY.companyLoading);
    show(false);
    show(true);
    await act(async () => pending.resolve(summary()));
    expect(await screen.findByRole("heading", { name: "What it does" })).toBeInTheDocument();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(1);
  });

  it("a failure isn't retried by itself; shows ClearStreet's text meanwhile; Try again asks", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachCompanySummary).mockRejectedValueOnce(
      appError("api", "Coach unavailable. Try again in a moment."),
    );
    const { client, show } = renderCard();
    expect(await screen.findByRole("alert")).toHaveTextContent("Coach unavailable.");
    expect(await screen.findByText("Apple designs phones.")).toBeInTheDocument();
    show(false);
    show(true);
    await act(() => client.invalidateQueries());
    await settle();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "What it does" })).toBeInTheDocument();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(2);
    expect(screen.queryByText("Apple designs phones.")).not.toBeInTheDocument();
  });

  it("Refresh asks for a new one, once; a failed refresh keeps the old text", async () => {
    const user = userEvent.setup();
    const { show } = renderCard();
    const refresh = await screen.findByRole("button", { name: "Refresh" });
    expect(refresh).toHaveAccessibleDescription(COACH_COPY.refreshHint);
    vi.mocked(ipc.coachCompanySummary).mockRejectedValueOnce(appError("api", "Not now."));
    await user.click(refresh);
    expect(await screen.findByRole("alert")).toHaveTextContent("Not now.");
    expect(screen.getByRole("heading", { name: "What it does" })).toBeInTheDocument();

    const pending = deferred<ReturnType<typeof answer>>();
    vi.mocked(ipc.coachCompanySummary).mockReturnValueOnce(pending.promise);
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(ipc.coachCompanySummary).toHaveBeenLastCalledWith(INST, true);
    // Still busy after leaving and coming back, so it can't be paid for twice.
    show(false);
    show(true);
    expect(await screen.findByRole("button", { name: "Refreshing…" })).toBeDisabled();
    await act(async () => pending.resolve(summary("### New one\nText.")));
    expect(await screen.findByRole("heading", { name: "New one" })).toBeInTheDocument();
    expect(ipc.coachCompanySummary).toHaveBeenCalledTimes(3);
  });

  it("coach off: ClearStreet's description, no coach request, no disclaimer", async () => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    renderCard();
    expect(await screen.findByText("Apple designs phones.")).toBeInTheDocument();
    expect(screen.getByText("From ClearStreet's company data.")).toBeInTheDocument();
    expect(ipc.coachCompanySummary).not.toHaveBeenCalled();
    expect(screen.queryByText(/The coach can be wrong/)).not.toBeInTheDocument();
  });

  it("coach off and no description", async () => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    research(null);
    renderCard();
    expect(await screen.findByText(COACH_COPY.noDescription)).toBeInTheDocument();
    expect(screen.queryByText(COACH_COPY.companyData)).not.toBeInTheDocument();
  });

  it("broad funds say what they are first, coach on or off", async () => {
    vi.mocked(ipc.guidedBroadFunds).mockResolvedValue([
      { symbol: "AAPL", instrumentId: INST, name: "Fund", whatItIs: "500 large US companies." },
    ]);
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    research(null);
    renderCard();
    expect(await screen.findByText("What it is: 500 large US companies.")).toBeInTheDocument();
    await settle();
    expect(screen.queryByText(COACH_COPY.noDescription)).not.toBeInTheDocument();
  });
});

describe("How it fits your plan", () => {
  const FIT: InstrumentFit = {
    money: "real",
    instrumentId: INST,
    symbol: "AAPL",
    owned: { value: "1204.50", weightPct: "8.2" },
    exampleAmount: "1000.00",
    weightAfterPct: "14.1",
    limitPct: "15.0",
    overLimit: false,
    sector: "Technology",
    sameSectorCount: 2,
    asOf: "2026-12-10T15:00:00Z",
  };
  const fit = (overrides: Partial<InstrumentFit> = {}) =>
    vi.mocked(ipc.guidedInstrumentFit).mockResolvedValue({ ...FIT, ...overrides });

  function renderCard() {
    const client = createQueryClient();
    const ui = (shown = true) => (
      <QueryClientProvider client={client}>
        {shown && <PlanFitCard instrumentId={INST} />}
      </QueryClientProvider>
    );
    const view = render(ui());
    return { client, show: (shown: boolean) => view.rerender(ui(shown)) };
  }
  const card = () => screen.getByTestId("plan-fit");
  const emit = (name: string, payload: unknown) =>
    act(async () => {
      listeners.get(name)?.({ payload });
      await new Promise((r) => setTimeout(r, 0));
    });

  it("says what is owned, the example, the limit and the sector; never asks the coach", async () => {
    fit();
    renderCard();
    expect(
      await screen.findByText("You own $1,204.50 (8.2% of your portfolio)."),
    ).toBeInTheDocument();
    expect(card()).toHaveTextContent("Buying $1,000 would make it 14.1% of your portfolio.");
    expect(card()).toHaveTextContent("Your limit is 15.0%.");
    expect(card()).toHaveTextContent("You already own 2 other Technology companies.");
    expect(screen.queryByTestId("fit-over-limit")).not.toBeInTheDocument();
    expect(ipc.coachStatus).not.toHaveBeenCalled();
    expect(within(card()).queryByLabelText(/Practice money/)).not.toBeInTheDocument();
  });

  it("amber only when Rust says it's over, whatever the numbers look like", async () => {
    fit({ overLimit: true, weightAfterPct: "15.0", limitPct: "15.0" });
    renderCard();
    expect(await screen.findByTestId("fit-over-limit")).toHaveTextContent("Your limit is 15.0%.");
  });

  it("not amber when Rust says it isn't over", async () => {
    fit({ overLimit: false, weightAfterPct: "99.0" });
    renderCard();
    await screen.findByText("Your limit is 15.0%.");
    expect(screen.queryByTestId("fit-over-limit")).not.toBeInTheDocument();
  });

  it("every unknown: lines are left out or said to be missing", async () => {
    fit({
      owned: { value: "50.00", weightPct: null },
      weightAfterPct: null,
      limitPct: null,
      sector: null,
      sameSectorCount: null,
    });
    renderCard();
    expect(await screen.findByText("You own $50.00.")).toBeInTheDocument();
    expect(card()).toHaveTextContent("Your portfolio's value isn't known right now");
    expect(card()).not.toHaveTextContent(/Buying|limit|other|null/);
  });

  it.each([
    [1, "You already own 1 other Technology company."],
    [0, null],
    [null, null],
  ])("sector line for %s", async (sameSectorCount, text) => {
    fit({ owned: null, sameSectorCount });
    renderCard();
    expect(await screen.findByText("You don't own any.")).toBeInTheDocument();
    if (text) expect(card()).toHaveTextContent(text);
    else expect(card()).not.toHaveTextContent("You already own");
  });

  it('a failed read is an error with Retry, never "You don\'t own any."', async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.guidedInstrumentFit).mockRejectedValueOnce(
      appError("server", "Couldn't read your holdings."),
    );
    renderCard();
    expect(await screen.findByText("Couldn't read your holdings.")).toBeInTheDocument();
    expect(screen.queryByText("You don't own any.")).not.toBeInTheDocument();
    fit();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(/You own/)).toBeInTheDocument();
  });

  it("a later failed read replaces an older answer", async () => {
    fit({ owned: null });
    const { client } = renderCard();
    await screen.findByText("You don't own any.");
    vi.mocked(ipc.guidedInstrumentFit).mockRejectedValue(appError("server", "Couldn't read it."));
    await act(() => client.invalidateQueries());
    expect(await screen.findByText("Couldn't read it.")).toBeInTheDocument();
    expect(screen.queryByText("You don't own any.")).not.toBeInTheDocument();
  });

  it("practice money shows the badge and follows practice holdings", async () => {
    useModeStore.getState().setState({ ...GUIDED_PRACTICE, epoch: 2 });
    fit({ money: "practice" });
    renderCard();
    await screen.findByText(/You own/);
    expect(
      within(card()).getByLabelText("Practice money: nothing is sent to ClearStreet"),
    ).toBeInTheDocument();
    const at = (quantity: string) => ({ positions: [{ instrumentId: INST, quantity }] });
    await emit("paper-update", at("1"));
    await emit("paper-update", at("1"));
    expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(1);
    await emit("paper-update", at("2"));
    expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(2);
  });

  it("reads again when holdings, the plan, the money or the account change", async () => {
    fit();
    renderCard();
    await screen.findByText(/You own/);
    const at = (quantity: string) => ({ positions: [{ instrument_id: INST, quantity }] });
    await emit("position-update", at("1"));
    await emit("position-update", at("1"));
    expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(1);
    await emit("position-update", at("3"));
    expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(2);
    await emit("plan-health", {});
    expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(3);
    act(() => connect(2));
    await waitFor(() => expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(4));
    act(() => useModeStore.getState().setState({ ...GUIDED_PRACTICE, epoch: 3 }));
    await waitFor(() => expect(ipc.guidedInstrumentFit).toHaveBeenCalledTimes(5));
  });

  it("coming back reads it again before showing anything", async () => {
    fit({ owned: null });
    const { show } = renderCard();
    await screen.findByText("You don't own any.");
    show(false);
    await settle();
    const pending = deferred<InstrumentFit>();
    vi.mocked(ipc.guidedInstrumentFit).mockReturnValueOnce(pending.promise);
    show(true);
    expect(screen.queryByText("You don't own any.")).not.toBeInTheDocument();
    await act(async () => pending.resolve(FIT));
    expect(await screen.findByText(/You own/)).toBeInTheDocument();
  });
});

describe("Analysts' average target", () => {
  const show = () =>
    render(
      <QueryClientProvider client={createQueryClient()}>
        <AnalystTarget instrumentId={INST} />
      </QueryClientProvider>,
    );
  const analysts = (price_target: { average: string } | null) =>
    vi.mocked(ipc.getResearch).mockResolvedValue({
      kind: "analysts",
      data: {
        date: "2026-12-09",
        distribution: null,
        rating: null,
        price_target: price_target && { high: "300", low: "200", currency: "USD", ...price_target },
      },
    });

  it("names the source and the date", async () => {
    analysts({ average: "250.50" });
    show();
    expect(await screen.findByTestId("analyst-target")).toHaveTextContent(
      "Analysts' average target: $250.50 (from ClearStreet analyst data, Dec 9, 2026)",
    );
  });

  it("shows nothing without a target or when the read fails", async () => {
    analysts(null);
    const first = show();
    await settle();
    expect(screen.queryByTestId("analyst-target")).not.toBeInTheDocument();
    first.unmount();
    vi.mocked(ipc.getResearch).mockRejectedValue(appError("network", "offline"));
    show();
    await settle();
    expect(screen.queryByTestId("analyst-target")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});
