import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Account, AccountBalances, SessionState } from "../../lib/types";
import { useCoachStore } from "../coach/coachStore";
import { useOmniStore } from "../omni/omniStore";
import { AccountPicker, accountOptionLabel } from "./AccountPicker";
import { useSessionStore } from "./sessionStore";

vi.mock("../../lib/ipc", () => ({
  listAccounts: vi.fn(),
  getBalances: vi.fn(),
  selectAccount: vi.fn(),
  coachCancel: vi.fn(() => Promise.resolve()),
}));

function connected(accountIds: number[], selectedAccountId: number): SessionState {
  return {
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds,
    selectedAccountId,
  };
}

function account(id: number, subtype: Account["subtype"]): Account {
  return {
    id,
    account_holder_entity_id: 1,
    account_holder_entity_kind: "NATURAL_PERSON",
    full_name: "Test",
    short_name: "T",
    open_date: "2025-01-02",
    options_level: 2,
    status: "ACTIVE",
    subtype,
    type: "CUSTOMER",
  };
}

function balances(accountId: number, marginType: AccountBalances["margin_type"]): AccountBalances {
  // Only the fields the picker reads matter here.
  return { account_id: accountId, margin_type: marginType } as AccountBalances;
}

function renderPicker() {
  const client = createQueryClient();
  const utils = render(
    <QueryClientProvider client={client}>
      <AccountPicker />
    </QueryClientProvider>,
  );
  return { client, ...utils };
}

describe("AccountPicker", () => {
  beforeEach(() => {
    vi.mocked(ipc.listAccounts).mockReset();
    vi.mocked(ipc.getBalances).mockReset();
    vi.mocked(ipc.selectAccount).mockReset();
    useSessionStore.getState().reset();
  });

  it("is hidden when there is only one account", () => {
    useSessionStore.getState().setSession(connected([19816], 19816));
    renderPicker();
    expect(screen.queryByLabelText("Account")).toBeNull();
    expect(ipc.listAccounts).not.toHaveBeenCalled();
    expect(ipc.getBalances).not.toHaveBeenCalled();
  });

  it("is hidden when not connected", () => {
    useSessionStore.getState().setSession({ state: "no_key" });
    renderPicker();
    expect(screen.queryByLabelText("Account")).toBeNull();
  });

  it("lists accounts and switches: select_account, new session, queries refetch", async () => {
    useSessionStore.getState().setSession(connected([19816, 22070], 19816));
    vi.mocked(ipc.listAccounts).mockResolvedValue([
      account(19816, "MARGIN"),
      account(22070, "CASH"),
    ]);
    vi.mocked(ipc.getBalances).mockResolvedValue(balances(19816, "REG_T"));
    vi.mocked(ipc.selectAccount).mockResolvedValue(connected([19816, 22070], 22070));

    const { client } = renderPicker();
    const invalidate = vi.spyOn(client, "invalidateQueries");
    // Omni state of the previous account (threads, live turns, dock).
    client.setQueryData(["omni", "turns", 19816], [{ turnId: "x" }]);
    client.setQueryData(["omni", "threads", 19816], []);
    useOmniStore.setState({ threadId: "t-1", view: "consent" });

    const select = screen.getByLabelText<HTMLSelectElement>("Account");
    expect(select.value).toBe("19816");
    await waitFor(() => {
      expect(screen.getByRole("option", { name: "Margin · ••••9816" })).toBeTruthy();
      expect(screen.getByRole("option", { name: "Cash · ••••2070" })).toBeTruthy();
    });

    fireEvent.change(select, { target: { value: "22070" } });

    await waitFor(() => expect(ipc.selectAccount).toHaveBeenCalledWith(22070));
    await waitFor(() => {
      const s = useSessionStore.getState().session;
      expect(s?.state === "connected" && s.selectedAccountId).toBe(22070);
    });
    await waitFor(() => expect(invalidate).toHaveBeenCalled());
    expect(client.getQueryCache().findAll({ queryKey: ["omni"] })).toHaveLength(0);
    expect(useOmniStore.getState()).toMatchObject({ threadId: null, view: "chat" });
    await waitFor(() =>
      expect(screen.getByLabelText<HTMLSelectElement>("Account").value).toBe("22070"),
    );
  });

  it("a switch stops the running coach answer; one started after it stays", async () => {
    useSessionStore.getState().setSession(connected([19816, 22070], 19816));
    vi.mocked(ipc.listAccounts).mockResolvedValue([]);
    vi.mocked(ipc.getBalances).mockResolvedValue(balances(19816, "REG_T"));
    const next = connected([19816, 22070], 22070);
    const ask = (requestId: string) => {
      const store = useCoachStore.getState();
      const id = store.begin({ kind: "ask", question: "Hi?" });
      store.attach(id, { requestId, conversationId: "c" });
    };
    useCoachStore.getState().clearConversation();
    ask("r1");
    vi.mocked(ipc.selectAccount).mockResolvedValueOnce(next);
    renderPicker();
    fireEvent.change(screen.getByLabelText("Account"), { target: { value: "22070" } });
    await waitFor(() => expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("r1"));
    await waitFor(() => expect(useCoachStore.getState().turns).toEqual([]));

    // `session-changed` got here first and has already cleared; this is a new question.
    vi.mocked(ipc.selectAccount).mockImplementationOnce(() => {
      useSessionStore.getState().setSession(connected([19816, 22070], 19816));
      ask("r2");
      return Promise.resolve(connected([19816, 22070], 19816));
    });
    await waitFor(() => expect(screen.getByLabelText("Account")).toBeEnabled());
    fireEvent.change(screen.getByLabelText("Account"), { target: { value: "19816" } });
    await waitFor(() => expect(ipc.selectAccount).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByLabelText("Account")).toBeEnabled());
    expect(useCoachStore.getState().turns).toHaveLength(1);
    expect(ipc.coachCancel).toHaveBeenCalledTimes(1);
  });

  it("surfaces a failed switch as a session error", async () => {
    useSessionStore.getState().setSession(connected([19816, 22070], 19816));
    vi.mocked(ipc.listAccounts).mockResolvedValue([]);
    vi.mocked(ipc.getBalances).mockResolvedValue(balances(19816, "REG_T"));
    vi.mocked(ipc.selectAccount).mockRejectedValue({ kind: "internal", message: "Nope." });

    renderPicker();
    fireEvent.change(screen.getByLabelText("Account"), { target: { value: "22070" } });

    await waitFor(() =>
      expect(useSessionStore.getState().sessionError).toEqual({
        kind: "internal",
        message: "Nope.",
      }),
    );
  });
});

describe("accountOptionLabel (UI_SPEC §4)", () => {
  it("uses balances margin_type first, then account subtype", () => {
    expect(accountOptionLabel(19816, balances(19816, "NONE"), account(19816, "MARGIN"))).toBe(
      "Cash · ••••9816",
    );
    expect(accountOptionLabel(19816, balances(19816, "PORTFOLIO_MARGIN"), undefined)).toBe(
      "Margin · ••••9816",
    );
    // Balances for another account are ignored.
    expect(accountOptionLabel(22070, balances(19816, "REG_T"), account(22070, "CASH"))).toBe(
      "Cash · ••••2070",
    );
    expect(accountOptionLabel(22070, undefined, undefined)).toBe("Account · ••••2070");
  });
});
