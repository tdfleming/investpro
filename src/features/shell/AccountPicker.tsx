import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { balancesKey } from "../../lib/events";
import { fmtAccount } from "../../lib/format";
import { clearCoachOnSessionChange } from "../coach/coachStore";
import { resetOmniState } from "../omni/queries";
import { getBalances, listAccounts, selectAccount } from "../../lib/ipc";
import { toAppError, type Account, type AccountBalances } from "../../lib/types";
import { useSessionStore } from "./sessionStore";

/**
 * Option text per UI_SPEC §4: `Margin · ••••9816`. The type comes from the balances
 * `margin_type` when known (`NONE` → Cash), else from the account's `subtype`.
 */
export function accountOptionLabel(
  id: number,
  balances: AccountBalances | undefined,
  account: Account | undefined,
): string {
  let kind = "Account";
  if (balances && balances.account_id === id) {
    kind = balances.margin_type === "NONE" ? "Cash" : "Margin";
  } else if (account?.subtype === "CASH") {
    kind = "Cash";
  } else if (account?.subtype === "MARGIN") {
    kind = "Margin";
  }
  return `${kind} · ${fmtAccount(id)}`;
}

/** Top-bar account `<select>`; renders nothing when there is only one account. */
export function AccountPicker() {
  const session = useSessionStore((s) => s.session);
  const setSession = useSessionStore((s) => s.setSession);
  const setSessionError = useSessionStore((s) => s.setSessionError);
  const queryClient = useQueryClient();
  const [switching, setSwitching] = useState(false);

  const connected = session?.state === "connected" ? session : null;
  const accountIds = connected?.accountIds ?? [];
  const selectedId = connected?.selectedAccountId;
  const visible = accountIds.length > 1 && selectedId !== undefined;

  const accounts = useQuery({
    queryKey: ["accounts"],
    queryFn: listAccounts,
    enabled: visible,
  });
  const balances = useQuery({
    queryKey: balancesKey(selectedId),
    queryFn: getBalances,
    enabled: visible,
  });

  if (!visible) return null;

  async function handleChange(nextId: number) {
    if (nextId === selectedId) return;
    setSwitching(true);
    try {
      // Rust switches the account and restarts the account pollers.
      const next = await selectAccount(nextId);
      // Omni threads, turns and suggestions belong to the previous account.
      resetOmniState(queryClient);
      // Usually `session-changed` got here first, and a question may already follow it.
      clearCoachOnSessionChange(useSessionStore.getState().session, next);
      setSession(next);
      // Refetch everything on screen for the new account.
      await queryClient.invalidateQueries();
    } catch (err) {
      setSessionError(toAppError(err));
    } finally {
      setSwitching(false);
    }
  }

  return (
    <div className="flex items-center">
      <label htmlFor="account-picker" className="sr-only">
        Account
      </label>
      <select
        id="account-picker"
        value={selectedId}
        disabled={switching}
        onChange={(e) => void handleChange(Number(e.target.value))}
        className="h-8 rounded-sm border border-line bg-s2 px-2.5 font-num text-[13px] text-text tabular-nums hover:bg-s3 disabled:opacity-60"
      >
        {accountIds.map((id) => (
          <option key={id} value={id} className="bg-s1 text-text">
            {accountOptionLabel(
              id,
              balances.data,
              accounts.data?.find((a) => a.id === id),
            )}
          </option>
        ))}
      </select>
    </div>
  );
}
