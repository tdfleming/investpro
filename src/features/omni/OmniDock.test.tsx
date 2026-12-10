import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { OmniResponseEvent } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { COMPOSER_FOOTER } from "./Composer";
import { NOT_ENTITLED_TEXT, OmniAccessSetting } from "./Consent";
import { OmniDock } from "./OmniDock";
import { useOmniStore } from "./omniStore";
import { PARTS_FAILED } from "./MessageList";
import { resetOmniState, useOmniResponses } from "./queries";
import { ACCOUNT, SETTINGS, renderWithProviders } from "./testUtils";
import { OMNI_INTERRUPTED } from "./turns";
import { unnamedControls } from "../../test/a11y";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getSettings: vi.fn(),
  updateSettings: vi.fn(),
  omniEntitlementStatus: vi.fn(),
  omniAgreements: vi.fn(),
  omniEnable: vi.fn(),
  omniOptOut: vi.fn(),
  omniListThreads: vi.fn(),
  omniGetMessages: vi.fn(),
  omniSend: vi.fn(),
  omniCancel: vi.fn(),
  omniFeedback: vi.fn(),
  omniActionToDrafts: vi.fn(),
  validateOrder: vi.fn(),
  listOrders: vi.fn(),
  openChartWindow: vi.fn(),
  searchInstruments: vi.fn(),
  cancelOrder: vi.fn(),
  // Must never be called from Omni:
  previewBatch: vi.fn(),
  submitBatch: vi.fn(),
  previewReplace: vi.fn(),
  submitReplace: vi.fn(),
}));

function Harness() {
  useOmniResponses();
  return <OmniDock />;
}

async function emit(payload: OmniResponseEvent) {
  await waitFor(() => expect(listeners.get("omni-response")).toBeDefined());
  await act(async () => {
    listeners.get("omni-response")?.({ payload });
    await new Promise((r) => setTimeout(r, 0));
  });
}

const AGREEMENT = {
  agreement_id: "01JZ",
  agreement_key: "omni_account_data_access",
  version: 3,
  title: "Omni AI account data access",
  document_content: "By continuing, you consent to Omni AI reading your account data...",
  document_sha256: "abc",
  entitlement_codes: ["omni.account_data"],
};

beforeEach(() => {
  listeners.clear();
  for (const fn of Object.values(ipc)) {
    if (typeof fn === "function" && "mockReset" in fn) (fn as ReturnType<typeof vi.fn>).mockReset();
  }
  vi.mocked(ipc.getSettings).mockResolvedValue(SETTINGS);
  vi.mocked(ipc.updateSettings).mockImplementation((patch) =>
    Promise.resolve({ ...SETTINGS, ...patch }),
  );
  vi.mocked(ipc.omniListThreads).mockResolvedValue([]);
  vi.mocked(ipc.omniGetMessages).mockResolvedValue([]);
  vi.mocked(ipc.omniAgreements).mockResolvedValue([AGREEMENT]);
  vi.mocked(ipc.listOrders).mockResolvedValue({ items: [] });
  useOmniStore.getState().reset();
  useOmniStore.getState().setOpen(true);
  useSessionStore.setState({
    session: {
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [ACCOUNT],
      selectedAccountId: ACCOUNT,
    },
  });
});

describe("entitlement gating and consent (P4-01)", () => {
  it("shows the not-entitled panel, then the consent screen; Enable sends the agreement keys", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniEntitlementStatus)
      .mockResolvedValueOnce({ enabled: false })
      .mockResolvedValue({ enabled: true });
    vi.mocked(ipc.omniEnable).mockResolvedValue(undefined);
    renderWithProviders(<Harness />);

    expect(await screen.findByText(NOT_ENTITLED_TEXT)).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Message Omni" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Review and enable…" }));

    // Agreements list: each agreement readable in full.
    const list = await screen.findByRole("list", { name: "Agreements" });
    expect(within(list).getByText("Omni AI account data access")).toBeInTheDocument();
    expect(within(list).getByText(/By continuing, you consent/)).toBeInTheDocument();
    expect(ipc.omniEnable).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Enable" }));
    // Exactly what was shown: key, id and document hash.
    expect(ipc.omniEnable).toHaveBeenCalledWith(ACCOUNT, [
      { agreementKey: "omni_account_data_access", agreementId: "01JZ", documentSha256: "abc" },
    ]);
    // Back to the chat once enabled.
    expect(await screen.findByRole("textbox", { name: "Message Omni" })).toBeInTheDocument();
  });

  it("'Not now' leaves Omni disabled and goes back", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: false });
    renderWithProviders(<Harness />);
    await user.click(await screen.findByRole("button", { name: "Review and enable…" }));
    await user.click(await screen.findByRole("button", { name: "Not now" }));
    expect(await screen.findByText(NOT_ENTITLED_TEXT)).toBeInTheDocument();
    expect(ipc.omniEnable).not.toHaveBeenCalled();
  });

  it("shows an enable error and stays on the consent screen", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: false });
    vi.mocked(ipc.omniEnable).mockRejectedValue({ kind: "api", message: "Agreement outdated." });
    renderWithProviders(<Harness />);
    await user.click(await screen.findByRole("button", { name: "Review and enable…" }));
    await user.click(await screen.findByRole("button", { name: "Enable" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Agreement outdated.");
    expect(screen.getByRole("button", { name: "Not now" })).toBeInTheDocument();
  });

  it("a changed agreement is refused, fetched again and shown before it can be accepted", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniEntitlementStatus)
      .mockResolvedValueOnce({ enabled: false })
      .mockResolvedValue({ enabled: true });
    const v4 = {
      ...AGREEMENT,
      agreement_id: "01JZ-v4",
      version: 4,
      document_content: "Version four text.",
      document_sha256: "def",
    };
    vi.mocked(ipc.omniAgreements).mockResolvedValueOnce([AGREEMENT]).mockResolvedValue([v4]);
    vi.mocked(ipc.omniEnable)
      .mockRejectedValueOnce({
        kind: "validation",
        message: "The agreement changed. Please review it again.",
      })
      .mockResolvedValue(undefined);
    renderWithProviders(<Harness />);
    await user.click(await screen.findByRole("button", { name: "Review and enable…" }));
    await screen.findByText(/By continuing, you consent/);
    await user.click(screen.getByRole("button", { name: "Enable" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The agreement changed. Please review it again.",
    );
    // The new text replaces the old one; still on the consent screen.
    expect(await screen.findByText("Version four text.")).toBeInTheDocument();
    expect(screen.queryByText(/By continuing, you consent/)).not.toBeInTheDocument();
    const enable = screen.getByRole("button", { name: "Enable" });
    await waitFor(() => expect(enable).toBeEnabled());
    await user.click(enable);
    expect(ipc.omniEnable).toHaveBeenLastCalledWith(ACCOUNT, [
      { agreementKey: "omni_account_data_access", agreementId: "01JZ-v4", documentSha256: "def" },
    ]);
  });

  it("Settings 'Turn off Omni access' calls omni_opt_out", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniEntitlementStatus)
      .mockResolvedValueOnce({ enabled: true })
      .mockResolvedValue({ enabled: false });
    vi.mocked(ipc.omniOptOut).mockResolvedValue(undefined);
    renderWithProviders(<OmniAccessSetting />);
    await user.click(await screen.findByRole("button", { name: "Turn off Omni access" }));
    expect(ipc.omniOptOut).toHaveBeenCalledTimes(1);
    expect(await screen.findByRole("status")).toHaveTextContent("Off");
  });
});

describe("chat (P4-04)", () => {
  beforeEach(() => {
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: true });
  });

  it("sends with Enter (new thread), renders thinking, three dots, then the final answer", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-1" });
    renderWithProviders(<Harness />);

    expect(await screen.findByText(COMPOSER_FOOTER)).toBeInTheDocument();
    const send = screen.getByRole("button", { name: "Send message" });
    expect(send).toBeDisabled();

    const box = screen.getByRole("textbox", { name: "Message Omni" });
    await user.type(box, "Buy 1 AAPL at 150 limit{Enter}");
    expect(ipc.omniSend).toHaveBeenCalledWith(ACCOUNT, "Buy 1 AAPL at 150 limit", undefined);
    expect(await screen.findByTestId("omni-user-message")).toHaveTextContent(
      "Buy 1 AAPL at 150 limit",
    );
    expect(box).toHaveValue("");

    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "running",
      parts: [{ type: "thinking", thoughts: ["Reading positions", "Checking AAPL quote"] }],
      final: false,
    });
    const indicator = screen
      .getAllByRole("status")
      .find((s) => s.textContent?.includes("Checking AAPL quote"));
    expect(indicator).toBeDefined();
    expect(screen.getByRole("button", { name: "Stop" })).toBeInTheDocument();
    // Can't send again while Omni is answering.
    await user.type(box, "more");
    expect(screen.getByRole("button", { name: "Send message" })).toBeDisabled();

    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      parts: [
        { type: "thinking", thoughts: ["Reading positions", "Checking AAPL quote"] },
        { type: "text", text: "Here is a limit order for 1 AAPL at 150." },
      ],
      final: true,
    });
    expect(screen.getByTestId("omni-assistant-text")).toHaveTextContent("Here is a limit order");
    expect(screen.queryByRole("button", { name: "Stop" })).not.toBeInTheDocument();
    expect(screen.getAllByText("(done)")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Send message" })).toBeEnabled();
    // The new thread is now selected.
    expect(useOmniStore.getState().threadId).toBe("t-1");
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it("P8-05: a succeeded answer gets feedback for its output message; a running one doesn't", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-1" });
    vi.mocked(ipc.omniFeedback).mockResolvedValue(undefined);
    renderWithProviders(<Harness />);
    const box = await screen.findByRole("textbox", { name: "Message Omni" });
    await user.type(box, "How is AAPL?{Enter}");
    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "running",
      parts: [{ type: "text", text: "AAPL is" }],
      final: false,
    });
    expect(screen.queryByRole("button", { name: "Helpful" })).not.toBeInTheDocument();
    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      parts: [{ type: "text", text: "AAPL is up today." }],
      final: true,
      outputMessageId: "msg-out-1",
    });
    await user.click(screen.getByRole("button", { name: "Not helpful" }));
    await user.click(screen.getByRole("button", { name: "Send feedback" }));
    expect(ipc.omniFeedback).toHaveBeenCalledWith("msg-out-1", "down", undefined);
    expect(await screen.findByText("Thanks for the feedback")).toBeInTheDocument();
  });

  it("Shift+Enter adds a newline instead of sending", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Harness />);
    const box = await screen.findByRole("textbox", { name: "Message Omni" });
    await user.type(box, "line one{Shift>}{Enter}{/Shift}line two");
    expect(ipc.omniSend).not.toHaveBeenCalled();
    expect(box).toHaveValue("line one\nline two");
  });

  it("shows the interrupted message on a failed response", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-9" });
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    await emit({
      accountId: ACCOUNT,
      responseId: "r-9",
      threadId: "t-1",
      status: "failed",
      parts: [],
      final: true,
    });
    expect(await screen.findByText(OMNI_INTERRUPTED)).toBeInTheDocument();
  });

  it("Stop calls omni_cancel for the polled response", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-2" });
    vi.mocked(ipc.omniCancel).mockResolvedValue(undefined);
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    await user.click(await screen.findByRole("button", { name: "Stop" }));
    expect(ipc.omniCancel).toHaveBeenCalledWith("r-2");
    await emit({
      accountId: ACCOUNT,
      responseId: "r-2",
      threadId: "t-1",
      status: "canceled",
      parts: [],
      final: true,
    });
    expect(await screen.findByText("Stopped.")).toBeInTheDocument();
  });

  it("loads a thread's history and sends follow-ups to that thread", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniListThreads).mockResolvedValue([
      { id: "t-7", title: "AAPL ideas", created_at: "2026-12-07", updated_at: "2026-12-07" },
    ]);
    vi.mocked(ipc.omniGetMessages).mockResolvedValue([
      {
        id: "m-2",
        thread_id: "t-7",
        seq: 2,
        role: "ASSISTANT",
        outcome: "completed",
        content: { parts: [{ type: "text", text: "AAPL is up today." }] },
        created_at: "2026-12-07",
      },
      {
        id: "m-1",
        thread_id: "t-7",
        seq: 1,
        role: "USER",
        outcome: "completed",
        content: { parts: [{ type: "text", text: "How is AAPL?" }] },
        created_at: "2026-12-07",
      },
    ]);
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-7", responseId: "r-3" });
    renderWithProviders(<Harness />);
    const select = await screen.findByRole("combobox", { name: "Thread" });
    await screen.findByRole("option", { name: "AAPL ideas" });
    await user.selectOptions(select, "t-7");
    expect(ipc.omniGetMessages).toHaveBeenCalledWith("t-7");
    const log = screen.getByRole("log", { name: "Omni conversation" });
    await within(log).findByText("AAPL is up today.");
    // P8-05: the completed assistant message (only) has feedback buttons.
    expect(within(log).getAllByRole("button", { name: "Helpful" })).toHaveLength(1);
    // Ordered by seq: the user message first.
    expect(log.textContent?.indexOf("How is AAPL?")).toBeLessThan(
      log.textContent?.indexOf("AAPL is up today.") ?? 0,
    );
    await user.type(screen.getByRole("textbox", { name: "Message Omni" }), "And MSFT?{Enter}");
    expect(ipc.omniSend).toHaveBeenCalledWith(ACCOUNT, "And MSFT?", "t-7");

    await user.click(screen.getByRole("button", { name: "New thread" }));
    expect(useOmniStore.getState().threadId).toBeNull();
  });

  it("shows a send error", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockRejectedValue({
      kind: "network",
      message: "Can't reach ClearStreet.",
    });
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    expect(await screen.findByText("Can't reach ClearStreet.")).toBeInTheDocument();
  });
});

describe("account scoping", () => {
  beforeEach(() => {
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: true });
  });

  it("ignores omni-response events for another account", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-1" });
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    await screen.findByTestId("omni-user-message");
    await emit({
      accountId: 22070,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      parts: [{ type: "text", text: "Other account's answer" }],
      final: true,
    });
    await emit({
      accountId: 22070,
      responseId: "r-other",
      threadId: "t-1",
      status: "succeeded",
      parts: [{ type: "text", text: "Stray answer" }],
      final: true,
    });
    expect(screen.queryByText("Other account's answer")).not.toBeInTheDocument();
    expect(screen.queryByText("Stray answer")).not.toBeInTheDocument();
    expect(screen.getAllByTestId("omni-turn")).toHaveLength(1);
  });

  it("switching account clears the dock and the previous account's turns", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-1" });
    const { client } = renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      parts: [{ type: "text", text: "First account's answer" }],
      final: true,
    });
    expect(screen.getByText("First account's answer")).toBeInTheDocument();
    expect(useOmniStore.getState().threadId).toBe("t-1");

    // What AccountPicker and the session-changed handler do.
    act(() => {
      resetOmniState(client);
      useSessionStore.setState({
        session: {
          state: "connected",
          host: "localhost:4011",
          build: "mock",
          accountIds: [ACCOUNT, 22070],
          selectedAccountId: 22070,
        },
      });
      useOmniStore.getState().setOpen(true);
    });
    expect(useOmniStore.getState().threadId).toBeNull();
    expect(client.getQueryCache().findAll({ queryKey: ["omni", "turns", ACCOUNT] })).toHaveLength(
      0,
    );
    await screen.findByRole("textbox", { name: "Message Omni" });
    expect(screen.queryByText("First account's answer")).not.toBeInTheDocument();
    // A late event for the old account is dropped.
    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      parts: [{ type: "text", text: "First account's answer" }],
      final: true,
    });
    expect(screen.queryByText("First account's answer")).not.toBeInTheDocument();
    expect(screen.queryByTestId("omni-turn")).not.toBeInTheDocument();
  });

  it("a send result that arrives after an account switch is dropped", async () => {
    const user = userEvent.setup();
    let resolve: (v: { threadId: string; responseId: string }) => void = () => undefined;
    vi.mocked(ipc.omniSend).mockReturnValue(new Promise((r) => (resolve = r)));
    const { client } = renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    act(() => {
      resetOmniState(client);
      useSessionStore.setState({
        session: {
          state: "connected",
          host: "localhost:4011",
          build: "mock",
          accountIds: [ACCOUNT, 22070],
          selectedAccountId: 22070,
        },
      });
    });
    await act(async () => {
      resolve({ threadId: "t-1", responseId: "r-1" });
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(client.getQueryData(["omni", "turns", ACCOUNT])).toBeUndefined();
    expect(useOmniStore.getState().threadId).toBeNull();
  });
});

describe("robustness", () => {
  beforeEach(() => {
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: true });
    vi.mocked(ipc.omniSend).mockResolvedValue({ threadId: "t-1", responseId: "r-1" });
  });

  it("malformed parts are skipped, the rest still renders", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      final: true,
      parts: [
        null,
        "text",
        { type: "text", text: 5 },
        { type: "thinking", thoughts: "not a list" },
        { type: "thinking", thoughts: ["ok step", 7] },
        { type: "structured_action", action_id: "a-1", action: null },
        { type: "structured_action", action: { open_screener: {} } },
        { type: "text", text: "Still here." },
      ] as unknown as OmniResponseEvent["parts"],
    });
    expect(screen.getByText("Still here.")).toBeInTheDocument();
    expect(screen.getByText("ok step")).toBeInTheDocument();
    expect(screen.queryByTestId("omni-action-card")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Message Omni" })).toBeInTheDocument();
  });

  it("an answer that throws while rendering is contained by the error boundary", async () => {
    const user = userEvent.setup();
    const error = vi.spyOn(console, "error").mockImplementation(() => undefined);
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    const hostile = new Proxy(
      {},
      {
        has() {
          throw new Error("boom");
        },
      },
    );
    await emit({
      accountId: ACCOUNT,
      responseId: "r-1",
      threadId: "t-1",
      status: "succeeded",
      final: true,
      parts: [
        { type: "structured_action", action_id: "a-1", action: hostile },
      ] as unknown as OmniResponseEvent["parts"],
    });
    expect(screen.getByText(PARTS_FAILED)).toBeInTheDocument();
    // The dock still works.
    expect(screen.getByTestId("omni-user-message")).toHaveTextContent("hi");
    expect(screen.getByRole("textbox", { name: "Message Omni" })).toBeInTheDocument();
    error.mockRestore();
  });

  it("Stop shows omni_cancel's error instead of swallowing it", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniCancel).mockRejectedValue({
      kind: "network",
      message: "Can't reach ClearStreet.",
    });
    renderWithProviders(<Harness />);
    await user.type(await screen.findByRole("textbox", { name: "Message Omni" }), "hi{Enter}");
    await user.click(await screen.findByRole("button", { name: "Stop" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Can't reach ClearStreet.");
  });

  it("sends the text exactly as typed, and never a whitespace-only message", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Harness />);
    const box = await screen.findByRole("textbox", { name: "Message Omni" });
    await user.type(box, "   ");
    expect(screen.getByRole("button", { name: "Send message" })).toBeDisabled();
    await user.type(box, "{Enter}");
    expect(ipc.omniSend).not.toHaveBeenCalled();
    await user.clear(box);
    await user.type(box, "  hi there  {Enter}");
    expect(ipc.omniSend).toHaveBeenCalledWith(ACCOUNT, "  hi there  ", undefined);
  });
});

describe("dock", () => {
  beforeEach(() => {
    vi.mocked(ipc.omniEntitlementStatus).mockResolvedValue({ enabled: true });
  });

  it("is 460 px by default and saves keyboard resizes within 380–640", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Harness />);
    const handle = await screen.findByRole("separator", { name: "Resize Omni panel" });
    await waitFor(() => expect(handle).toHaveAttribute("aria-valuenow", "460"));
    expect(screen.getByTestId("omni-dock")).toHaveStyle({ width: "460px" });
    handle.focus();
    await user.keyboard("{ArrowLeft}");
    expect(ipc.updateSettings).toHaveBeenCalledWith({ omniDockWidth: 480 });
    await waitFor(() => expect(handle).toHaveAttribute("aria-valuenow", "480"));
    await user.keyboard("{End}");
    expect(ipc.updateSettings).toHaveBeenLastCalledWith({ omniDockWidth: 640 });
    await user.keyboard("{Home}");
    expect(ipc.updateSettings).toHaveBeenLastCalledWith({ omniDockWidth: 380 });
  });

  it("clamps an out-of-range saved width", async () => {
    vi.mocked(ipc.getSettings).mockResolvedValue({ ...SETTINGS, omniDockWidth: 9000 });
    renderWithProviders(<Harness />);
    const handle = await screen.findByRole("separator", { name: "Resize Omni panel" });
    await waitFor(() => expect(handle).toHaveAttribute("aria-valuenow", "640"));
  });

  it("closes with the close button and with Escape", async () => {
    const user = userEvent.setup();
    renderWithProviders(<Harness />);
    await user.click(await screen.findByRole("button", { name: "Close Omni" }));
    expect(screen.queryByTestId("omni-dock")).not.toBeInTheDocument();
    act(() => useOmniStore.getState().setOpen(true));
    const box = await screen.findByRole("textbox", { name: "Message Omni" });
    box.focus();
    await user.keyboard("{Escape}");
    expect(useOmniStore.getState().open).toBe(false);
  });

  it("every button has an accessible name", async () => {
    renderWithProviders(<Harness />);
    await screen.findByRole("textbox", { name: "Message Omni" });
    for (const b of screen.getAllByRole("button")) {
      expect(b).toHaveAccessibleName();
    }
  });
});
