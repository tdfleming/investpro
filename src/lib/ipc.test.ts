import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const ipc = await import("./ipc");

describe("ipc", () => {
  beforeEach(() => invoke.mockReset());

  it("calls app and account commands with expected names", async () => {
    invoke.mockResolvedValue({ version: "0.1.0", build: "mock", host: "localhost:4011" });
    await expect(ipc.getBuildInfo()).resolves.toEqual({
      version: "0.1.0",
      build: "mock",
      host: "localhost:4011",
    });
    expect(invoke).toHaveBeenCalledWith("get_build_info");

    invoke.mockReset();
    invoke.mockResolvedValue({});
    await ipc.getSettings();
    await ipc.updateSettings({ density: "comfortable" });
    await ipc.getBalances();
    await ipc.getMarketStatus();
    expect(invoke).toHaveBeenNthCalledWith(1, "get_settings");
    expect(invoke).toHaveBeenNthCalledWith(2, "update_settings", {
      patch: { density: "comfortable" },
    });
    expect(invoke).toHaveBeenNthCalledWith(3, "get_balances");
    expect(invoke).toHaveBeenNthCalledWith(4, "get_market_status");
  });
});

describe("research wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue({});
    const id = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
    await ipc.getResearch(id, "income");
    await ipc.getResearch(id, "transcripts", "tok-2");
    await ipc.getNews({ instrumentIds: [id], pageToken: "n2" });
    await ipc.openNewsLink("https://example.com/news/1");
    expect(invoke.mock.calls).toEqual([
      ["get_research", { instrumentId: id, kind: "income", pageToken: undefined }],
      ["get_research", { instrumentId: id, kind: "transcripts", pageToken: "tok-2" }],
      ["get_news", { params: { instrumentIds: [id], pageToken: "n2" } }],
      ["open_news_link", { url: "https://example.com/news/1" }],
    ]);
  });
});

describe("static content wrappers (N1-05)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names with no arguments", async () => {
    invoke.mockResolvedValue([]);
    await ipc.learnGlossary();
    await ipc.guidedBroadFunds();
    expect(invoke.mock.calls).toEqual([["learn_glossary"], ["guided_broad_funds"]]);
  });

  it("guidedPlanOrder passes the request as `req` (N3-03)", async () => {
    invoke.mockResolvedValue(null);
    const req = {
      instrumentId: "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b",
      side: "BUY" as const,
      amount: { dollars: "1000" },
      reason: "core_plan" as const,
    };
    await ipc.guidedPlanOrder(req);
    expect(invoke.mock.calls).toEqual([["guided_plan_order", { req }]]);
  });
});

describe("profile and plan wrappers (N1-04)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue(null);
    const profile = {
      goals: ["retirement" as const],
      horizonYears: 15,
      experience: "some" as const,
      drop20Reaction: "hold" as const,
      riskAnswers: { priority: "balance" },
      hasEmergencyFund: true,
      hasHighInterestDebt: false,
    };
    const plan = {
      title: "My plan",
      summary: "",
      targetMix: { corePct: "70", companiesPct: "20", cashPct: "10" },
      limits: {
        positionLimitPct: "10",
        hardCeilingPct: "35",
        coolOffOverPct: "20",
        driftBandPct: "5",
      },
      reviewEvery: "quarter" as const,
      wontDo: [],
      source: "user" as const,
    };
    await ipc.profileGet();
    await ipc.profileSave(profile);
    await ipc.planGet();
    await ipc.planListVersions();
    await ipc.planTemplate();
    await ipc.planSaveDraft(plan);
    await ipc.planAccept(3, "2026-12-10T15:00:00.123+00:00");
    await ipc.planHealth();
    expect(invoke.mock.calls).toEqual([
      ["profile_get"],
      ["profile_save", { profile }],
      ["plan_get"],
      ["plan_list_versions"],
      ["plan_template"],
      ["plan_save_draft", { plan }],
      ["plan_accept", { version: 3, createdAt: "2026-12-10T15:00:00.123+00:00" }],
      ["plan_health"],
    ]);
  });
});

describe("markets wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command name and an optional params object", async () => {
    invoke.mockResolvedValue([]);
    await ipc.getEconomicEvents();
    await ipc.getEconomicEvents({ days: 3 });
    expect(invoke.mock.calls).toEqual([
      ["get_economic_events", undefined],
      ["get_economic_events", { params: { days: 3 } }],
    ]);
  });
});

describe("live trading wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names", async () => {
    invoke.mockResolvedValue(false);
    await ipc.getLiveTrading();
    await ipc.setLiveTrading(true);
    await ipc.setLiveTrading(false);
    expect(invoke).toHaveBeenNthCalledWith(1, "get_live_trading");
    expect(invoke).toHaveBeenNthCalledWith(2, "set_live_trading", { on: true });
    expect(invoke).toHaveBeenNthCalledWith(3, "set_live_trading", { on: false });
  });
});

describe("settings and update wrappers (P8-03, P8-04)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and pass no path to open_logs_folder", async () => {
    invoke.mockResolvedValue(null);
    await ipc.openLogsFolder();
    await ipc.getPollIntervals();
    await expect(ipc.getAvailableUpdate()).resolves.toBeNull();
    expect(invoke.mock.calls).toEqual([
      ["open_logs_folder"],
      ["get_poll_intervals"],
      ["get_available_update"],
    ]);
  });
});

describe("session wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("pass arguments in camelCase", async () => {
    invoke.mockResolvedValue({ state: "no_key" });
    await ipc.connectAccount("k");
    await ipc.selectAccount(22070);
    await ipc.unlockKeyFile("pass phrase!");
    expect(invoke).toHaveBeenNthCalledWith(1, "connect_account", { key: "k" });
    expect(invoke).toHaveBeenNthCalledWith(2, "select_account", { accountId: 22070 });
    expect(invoke).toHaveBeenNthCalledWith(3, "unlock_key_file", { passphrase: "pass phrase!" });
  });
});

describe("accounts wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase args", async () => {
    invoke.mockResolvedValue([]);
    await ipc.listAccounts();
    await ipc.getPositions();
    await ipc.getPortfolioHistory("1M");
    await ipc.getExecutions("tok");
    expect(invoke).toHaveBeenNthCalledWith(1, "list_accounts");
    expect(invoke).toHaveBeenNthCalledWith(2, "get_positions");
    expect(invoke).toHaveBeenNthCalledWith(3, "get_portfolio_history", { range: "1M" });
    expect(invoke).toHaveBeenNthCalledWith(4, "get_executions", { pageToken: "tok" });
    await ipc.computeExposure([]);
    expect(invoke).toHaveBeenNthCalledWith(5, "compute_exposure", { positions: [] });
  });
});

describe("quote wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("pass owner and instrumentIds untouched", async () => {
    invoke.mockResolvedValue(undefined);
    await ipc.getSnapshots(["TSLA  270115C00250000"]);
    await ipc.setQuoteSubscriptions("ticket", ["TSLA  270115C00250000"]);
    await ipc.setQuoteSubscriptions("ticket", []);
    expect(invoke).toHaveBeenNthCalledWith(1, "get_snapshots", {
      instrumentIds: ["TSLA  270115C00250000"],
    });
    expect(invoke).toHaveBeenNthCalledWith(2, "set_quote_subscriptions", {
      owner: "ticket",
      instrumentIds: ["TSLA  270115C00250000"],
    });
    expect(invoke).toHaveBeenNthCalledWith(3, "set_quote_subscriptions", {
      owner: "ticket",
      instrumentIds: [],
    });
  });
});

describe("market wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("pass the search term and instrument id unchanged", async () => {
    invoke.mockResolvedValue(null);
    await ipc.searchInstruments("TSLA  2701");
    await ipc.getInstrument("TSLA  270115C00250000");
    await ipc.getBorrowRate("abc");
    expect(invoke).toHaveBeenNthCalledWith(1, "search_instruments", { q: "TSLA  2701" });
    expect(invoke).toHaveBeenNthCalledWith(2, "get_instrument", {
      instrumentId: "TSLA  270115C00250000",
    });
    expect(invoke).toHaveBeenNthCalledWith(3, "get_borrow_rate", { instrumentId: "abc" });
  });
});

describe("option chain wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("pass the underlying and expiry in camelCase", async () => {
    invoke.mockResolvedValue([]);
    await ipc.getOptionExpiries("tsla-id");
    await ipc.getOptionChain("tsla-id", "2027-01-15");
    expect(invoke).toHaveBeenNthCalledWith(1, "get_option_expiries", { underlyingId: "tsla-id" });
    expect(invoke).toHaveBeenNthCalledWith(2, "get_option_chain", {
      underlyingId: "tsla-id",
      expiry: "2027-01-15",
    });
  });
});

describe("watchlist wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("call the IPC.md command names with camelCase args", async () => {
    invoke.mockResolvedValue(undefined);
    await ipc.listWatchlists();
    await ipc.getWatchlist("w1");
    await ipc.createWatchlist("Tech");
    await ipc.deleteWatchlist("w1");
    await ipc.addWatchlistItem("w1", "TSLA  270115C00250000");
    await ipc.removeWatchlistItem("w1", "i1");
    expect(invoke).toHaveBeenNthCalledWith(1, "list_watchlists");
    expect(invoke).toHaveBeenNthCalledWith(2, "get_watchlist", { id: "w1" });
    expect(invoke).toHaveBeenNthCalledWith(3, "create_watchlist", { name: "Tech" });
    expect(invoke).toHaveBeenNthCalledWith(4, "delete_watchlist", { id: "w1" });
    expect(invoke).toHaveBeenNthCalledWith(5, "add_watchlist_item", {
      watchlistId: "w1",
      instrumentIdOrSymbol: "TSLA  270115C00250000",
    });
    expect(invoke).toHaveBeenNthCalledWith(6, "remove_watchlist_item", {
      watchlistId: "w1",
      itemId: "i1",
    });
  });
});

describe("order wrappers", () => {
  beforeEach(() => invoke.mockReset());

  const draft = {
    draftId: "d1",
    symbol: "TSLA  250117C00190000",
    side: "BUY" as const,
    quantity: "1",
    orderType: "LIMIT" as const,
    limitPrice: "17.85",
    timeInForce: "DAY" as const,
    strategy: "SOR" as const,
    extendedHours: false,
    source: "ticket" as const,
  };

  it("validate and preview pass drafts unchanged under IPC.md names", async () => {
    invoke.mockResolvedValue({});
    await ipc.validateOrder(draft);
    await ipc.previewBatch([draft]);
    await ipc.previewBatch([draft], "plan-1");
    expect(invoke.mock.calls).toEqual([
      ["validate_order", { draft }],
      ["preview_batch", { drafts: [draft], guidedPlanId: undefined }],
      ["preview_batch", { drafts: [draft], guidedPlanId: "plan-1" }],
    ]);
  });

  it("listOrders passes the filter under the IPC.md name", async () => {
    invoke.mockResolvedValue({ items: [] });
    await ipc.listOrders({ status: "open", pageToken: "p2" });
    expect(invoke).toHaveBeenCalledWith("list_orders", {
      filter: { status: "open", pageToken: "p2" },
    });
  });

  it("submit passes only the token", async () => {
    invoke.mockResolvedValue({ accepted: [], rejected: [], unknown: [] });
    await ipc.submitBatch("pv-1");
    expect(invoke).toHaveBeenCalledWith("submit_batch", { token: "pv-1" });
  });

  it("replace wrappers pass orderId/changes and only the token", async () => {
    invoke.mockResolvedValue({});
    await ipc.previewReplace("0195f6c7", { limitPrice: "49.00" });
    await ipc.submitReplace("rp-1");
    expect(invoke).toHaveBeenNthCalledWith(1, "preview_replace", {
      orderId: "0195f6c7",
      changes: { limitPrice: "49.00" },
    });
    expect(invoke).toHaveBeenNthCalledWith(2, "submit_replace", { token: "rp-1" });
  });

  it("cancel wrappers use the IPC.md names", async () => {
    invoke.mockResolvedValue({ requested: 0 });
    await ipc.cancelOrder("0195f6c7");
    await ipc.cancelAllOrders();
    expect(invoke).toHaveBeenNthCalledWith(1, "cancel_order", { orderId: "0195f6c7" });
    expect(invoke).toHaveBeenNthCalledWith(2, "cancel_all_orders");
  });

  it("unknown-order wrappers pass clientOrderId in camelCase", async () => {
    invoke.mockResolvedValue({ found: false });
    const id = "ip-0193a7f2-0000-7000-8000-000000000000";
    await ipc.checkUnknownOrder(id);
    await ipc.dismissUnknownOrder(id);
    await ipc.resubmitUnknownOrder(id);
    expect(invoke).toHaveBeenNthCalledWith(1, "check_unknown_order", { clientOrderId: id });
    expect(invoke).toHaveBeenNthCalledWith(2, "dismiss_unknown_order", { clientOrderId: id });
    expect(invoke).toHaveBeenNthCalledWith(3, "resubmit_unknown_order", { clientOrderId: id });
  });
});

describe("omni wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue(undefined);
    await ipc.omniEntitlementStatus();
    await ipc.omniAgreements();
    const shown = {
      agreementKey: "omni_account_data_access",
      agreementId: "01JZ",
      documentSha256: "e3b0",
    };
    await ipc.omniEnable(19816, [shown]);
    await ipc.omniOptOut();
    await ipc.omniListThreads();
    await ipc.omniGetMessages("t-1");
    await ipc.omniSend(19816, "Buy 1 AAPL at 150 limit");
    await ipc.omniSend(19816, "and MSFT?", "t-1");
    await ipc.omniCancel("r-1");
    await ipc.omniFeedback("m-1", "up");
    await ipc.omniActionToDrafts(19816, "r-1", "a-1");
    const calls = invoke.mock.calls;
    expect(calls[0]).toEqual(["omni_entitlement_status"]);
    expect(calls[1]).toEqual(["omni_agreements"]);
    expect(calls[2]).toEqual(["omni_enable", { accountId: 19816, agreements: [shown] }]);
    expect(calls[3]).toEqual(["omni_opt_out"]);
    expect(calls[4]).toEqual(["omni_list_threads"]);
    expect(calls[5]).toEqual(["omni_get_messages", { threadId: "t-1" }]);
    expect(calls[6]).toEqual([
      "omni_send",
      { accountId: 19816, threadId: undefined, text: "Buy 1 AAPL at 150 limit" },
    ]);
    expect(calls[7]).toEqual([
      "omni_send",
      { accountId: 19816, threadId: "t-1", text: "and MSFT?" },
    ]);
    expect(calls[8]).toEqual(["omni_cancel", { responseId: "r-1" }]);
    expect(calls[9]).toEqual([
      "omni_feedback",
      { messageId: "m-1", rating: "up", comment: undefined },
    ]);
    expect(calls[10]).toEqual([
      "omni_action_to_drafts",
      { accountId: 19816, responseId: "r-1", actionId: "a-1" },
    ]);
  });
});

describe("screener wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and argument keys", async () => {
    invoke.mockResolvedValue({});
    const filters = [
      { left: { name: "market_cap" }, op: { name: "GREATER_OR_EQUAL" }, right: [{ value: "1" }] },
    ];
    await ipc.getScreenerCatalog();
    await ipc.runScreener({ filters, page_token: "t" });
    await ipc.listSavedScreeners();
    await ipc.saveScreener({ name: "A", filters });
    await ipc.updateSavedScreener("s-1", { name: "B" });
    await ipc.deleteSavedScreener("s-1");
    expect(invoke.mock.calls).toEqual([
      ["get_screener_catalog"],
      ["run_screener", { req: { filters, page_token: "t" } }],
      ["list_saved_screeners"],
      ["save_screener", { req: { name: "A", filters } }],
      ["update_saved_screener", { id: "s-1", req: { name: "B" } }],
      ["delete_saved_screener", { id: "s-1" }],
    ]);
  });
});

describe("option instruction wrappers (P6-04)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and pass the request unchanged", async () => {
    invoke.mockResolvedValue({ remote: [], localRejected: [] });
    await ipc.listOptionInstructions();
    const req = {
      instrumentId: "e5e6e7e8-f5f6-a5a6-b5b6-b7b8b9babcbe",
      osiSymbol: "TSLA  270115C00250000",
      instructionType: "EXERCISE" as const,
      quantity: "2",
    };
    await ipc.submitOptionInstruction(req);
    expect(invoke).toHaveBeenNthCalledWith(1, "list_option_instructions");
    expect(invoke).toHaveBeenNthCalledWith(2, "submit_option_instruction", { req });
  });

  it("getDailyCloses uses the IPC.md name and camelCase arguments (N1-06)", async () => {
    const rows = [{ date: "2026-12-09", close: "210.12", source: "last_trade" }];
    invoke.mockResolvedValue(rows);
    const id = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
    await expect(ipc.getDailyCloses(id)).resolves.toEqual(rows);
    await ipc.getDailyCloses(id, 90);
    expect(invoke.mock.calls).toEqual([
      ["get_daily_closes", { instrumentId: id, days: undefined }],
      ["get_daily_closes", { instrumentId: id, days: 90 }],
    ]);
  });

  it("getOptionPositions calls the read-only get_option_positions (P8-02)", async () => {
    invoke.mockResolvedValue({ today: "2026-12-09", positions: [], pricesUnavailable: false });
    await ipc.getOptionPositions();
    expect(invoke).toHaveBeenCalledWith("get_option_positions");
  });

  it("rejects with a displayable AppError (src/lib/errors.ts)", async () => {
    const err = { kind: "blocked", message: "Turn on live trading to submit.", requestId: "r1" };
    invoke.mockRejectedValueOnce(err);
    await expect(ipc.submitBatch("t")).rejects.toBe(err);

    invoke.mockRejectedValueOnce("panicked at src/lib.rs:1");
    await expect(ipc.getSettings()).rejects.toEqual({
      kind: "internal",
      message: "Something went wrong inside InvestPro. This is a bug; please report it.",
    });

    invoke.mockRejectedValueOnce({ kind: "network", message: "" });
    await expect(ipc.getSettings()).rejects.toEqual({
      kind: "network",
      message: "Couldn't reach ClearStreet. Check your connection and try again.",
    });
  });
});

describe("mode wrappers (N1-03)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue({});
    await ipc.modeGet();
    await ipc.modeSetPro();
    await ipc.modeSetGuided();
    await ipc.modeSetMoney("real");
    await ipc.modeProCheckQuestions();
    await ipc.modeProCheckSubmit({ limit_order: "b" });
    expect(invoke.mock.calls).toEqual([
      ["mode_get"],
      ["mode_set_pro"],
      ["mode_set_guided"],
      ["mode_set_money", { money: "real" }],
      ["mode_pro_check_questions"],
      ["mode_pro_check_submit", { answers: { limit_order: "b" } }],
    ]);
  });

  it("passes the dialog's cancelled_by_user through as an AppError", async () => {
    invoke.mockRejectedValueOnce({
      kind: "cancelled_by_user",
      message: "Cancelled. Nothing was sent.",
    });
    await expect(ipc.modeSetPro()).rejects.toMatchObject({ kind: "cancelled_by_user" });
  });
});

describe("paper wrappers (N2-02)", () => {
  beforeEach(() => invoke.mockReset());

  const draft = {
    draftId: "d1",
    symbol: "VTI",
    side: "BUY" as const,
    quantity: "1",
    orderType: "MARKET" as const,
    timeInForce: "DAY" as const,
    strategy: "SOR" as const,
    extendedHours: false,
    source: "ticket" as const,
  };

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue({});
    await ipc.paperGetAccount();
    await ipc.paperCreateAccount("10000");
    await ipc.paperResetAccount("25000");
    await ipc.paperGetPositions();
    await ipc.paperListOrders({ status: "open" });
    await ipc.paperListFills();
    await ipc.paperListFills("50");
    await ipc.paperPreview([draft]);
    await ipc.paperPreview([draft], "plan-1");
    await ipc.paperSubmit("pt-abc");
    await ipc.paperCancelOrder("pp-1");
    expect(invoke.mock.calls).toEqual([
      ["paper_get_account"],
      ["paper_create_account", { startingCash: "10000" }],
      ["paper_reset_account", { startingCash: "25000" }],
      ["paper_get_positions"],
      ["paper_list_orders", { filter: { status: "open" } }],
      ["paper_list_fills", { pageToken: undefined }],
      ["paper_list_fills", { pageToken: "50" }],
      ["paper_preview", { drafts: [draft], guidedPlanId: undefined }],
      ["paper_preview", { drafts: [draft], guidedPlanId: "plan-1" }],
      ["paper_submit", { token: "pt-abc" }],
      ["paper_cancel_order", { orderId: "pp-1" }],
    ]);
  });

  it("passes a real-money refusal through as a blocked AppError", async () => {
    invoke.mockRejectedValueOnce({ kind: "blocked", message: "You're using real money." });
    await expect(ipc.paperSubmit("pt-abc")).rejects.toMatchObject({ kind: "blocked" });
  });
});

describe("journal wrappers (N3-04)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue({ items: [] });
    await ipc.journalList();
    await ipc.journalList({ money: "practice", pageToken: "0193" });
    await ipc.journalAdd({ money: "real", note: "Why I hold VTI." });
    await ipc.journalUpdate("0193", { outcomeNote: "Held through the dip." });
    expect(invoke.mock.calls).toEqual([
      ["journal_list", { filter: {} }],
      ["journal_list", { filter: { money: "practice", pageToken: "0193" } }],
      ["journal_add", { entry: { money: "real", note: "Why I hold VTI." } }],
      ["journal_update", { id: "0193", patch: { outcomeNote: "Held through the dip." } }],
    ]);
  });
});

describe("coach wrappers (N4-02)", () => {
  beforeEach(() => invoke.mockReset());

  it("use the IPC.md command names and camelCase arguments", async () => {
    invoke.mockResolvedValue({});
    const ask = { model: "claude-sonnet-5-5", effort: "low" } as const;
    await ipc.coachStatus();
    await ipc.coachConsentText();
    await ipc.coachConsentAccept(1);
    await ipc.coachOptOut();
    await ipc.coachSetKey("test-key");
    await ipc.coachSetKey("test-key", "long passphrase");
    await ipc.coachForgetKey();
    await ipc.coachGetSettings();
    await ipc.coachUpdateSettings({ monthlyCap: "25.00", routes: { ask } });
    await ipc.coachUsage();
    await ipc.coachUsage("2026-11");
    expect(invoke.mock.calls).toEqual([
      ["coach_status"],
      ["coach_consent_text"],
      ["coach_consent_accept", { version: 1 }],
      ["coach_opt_out"],
      ["coach_set_key", { key: "test-key", passphrase: undefined }],
      ["coach_set_key", { key: "test-key", passphrase: "long passphrase" }],
      ["coach_forget_key"],
      ["coach_get_settings"],
      ["coach_update_settings", { patch: { monthlyCap: "25.00", routes: { ask } } }],
      ["coach_usage", { month: undefined }],
      ["coach_usage", { month: "2026-11" }],
    ]);
  });
});
