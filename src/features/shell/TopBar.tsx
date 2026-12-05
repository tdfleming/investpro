import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import logoUrl from "../../assets/logo.svg";
import { fmtAccount } from "../../lib/format";
import { selectAccount } from "../../lib/ipc";
import { toAppError, type AccountBalances } from "../../lib/types";
import { useSessionStore } from "./sessionStore";

export function TopBar() {
  const session = useSessionStore((s) => s.session);
  const setSession = useSessionStore((s) => s.setSession);
  const queryClient = useQueryClient();
  const [switching, setSwitching] = useState(false);

  const connected = session?.state === "connected" ? session : null;
  const accountIds = connected?.accountIds ?? [];
  const selectedId = connected?.selectedAccountId;

  const currentBalances =
    selectedId !== undefined
      ? queryClient.getQueryData<AccountBalances>(["balances", selectedId])
      : undefined;

  async function handleAccountChange(nextId: number) {
    if (!connected || nextId === selectedId) return;
    setSwitching(true);
    try {
      const next = await selectAccount(nextId);
      setSession(next);
      await queryClient.invalidateQueries({ queryKey: ["balances"] });
    } catch (err) {
      // Errors on account switch are rare; surface via session store error banner if needed.
      useSessionStore.getState().setSessionError(toAppError(err));
    } finally {
      setSwitching(false);
    }
  }

  function formatAccountOption(id: number): string {
    if (id === selectedId && currentBalances) {
      const kind = currentBalances.margin_type === "NONE" ? "Cash" : "Margin";
      return `${kind} · ${fmtAccount(id)}`;
    }
    return `Account · ${fmtAccount(id)}`;
  }

  return (
    <header className="flex h-[52px] shrink-0 items-center justify-between gap-3 border-b border-line bg-s1 px-3">
      <div className="flex min-w-0 items-center gap-3">
        {/* Brand mark (UI_SPEC §4) */}
        <div className="flex shrink-0 items-center gap-2">
          <img src={logoUrl} alt="" width={26} height={26} className="h-[26px] w-[26px]" />
          <span className="text-[17px] leading-none font-extrabold tracking-[-0.02em]">
            <span className="text-text">Invest</span>
            <span className="text-accent-text">Pro</span>
          </span>
        </div>

        {/* Account picker: hidden when there is only one account (UI_SPEC §4) */}
        {accountIds.length > 1 && selectedId !== undefined && (
          <div className="flex items-center">
            <label htmlFor="account-picker" className="sr-only">
              Account
            </label>
            <select
              id="account-picker"
              value={selectedId}
              disabled={switching}
              onChange={(e) => void handleAccountChange(Number(e.target.value))}
              className="h-8 rounded-sm border border-line bg-s2 px-2.5 font-num text-[13px] text-text tabular-nums hover:bg-s3 disabled:opacity-60"
            >
              {accountIds.map((id) => (
                <option key={id} value={id} className="bg-s1 text-text">
                  {formatAccountOption(id)}
                </option>
              ))}
            </select>
          </div>
        )}

        {/* Search placeholder (enabled in P2-02) */}
        <div className="relative w-64">
          <label htmlFor="global-search" className="sr-only">
            Search symbols
          </label>
          <input
            id="global-search"
            type="search"
            disabled
            placeholder="Search ⌘K"
            title="Symbol search arrives in Phase 2"
            className="h-8 w-full cursor-not-allowed rounded-sm border border-line bg-bg px-3 text-[13px] text-text placeholder:text-muted opacity-70"
          />
        </div>
      </div>

      <div className="flex shrink-0 items-center gap-2.5">
        {/* Market status placeholder (live clock poller arrives in P1-02) */}
        <div className="flex items-center gap-1.5 px-2 text-[12px] text-muted">
          <span
            aria-hidden="true"
            className="inline-block h-2 w-2 rounded-pill border border-muted"
          />
          <span>Market status</span>
        </div>

        {/* Live trading toggle placeholder, disabled until P3-04 (UI_SPEC §6.1) */}
        <button
          type="button"
          disabled
          aria-pressed="false"
          title="Live trading toggle arrives in Phase 3"
          className="flex h-8 cursor-not-allowed items-center gap-1.5 rounded-sm border border-line bg-s2 px-2.5 text-[12px] font-semibold tracking-[0.04em] text-text-2 uppercase opacity-60"
        >
          <span
            aria-hidden="true"
            className="inline-block h-2 w-2 rounded-pill border border-text-2"
          />
          <span>LIVE TRADING OFF</span>
        </button>

        {/* Cancel all kill switch placeholder, disabled when 0 open orders (UI_SPEC §4) */}
        <button
          type="button"
          disabled
          aria-disabled="true"
          title="No open orders"
          className="h-8 cursor-not-allowed rounded-sm bg-danger px-3 text-[13px] font-medium text-white opacity-40"
        >
          Cancel all (0)
        </button>

        {/* Omni AI dock button placeholder (enabled in Phase 4) */}
        <button
          type="button"
          disabled
          aria-label="Open Omni AI"
          title="Omni AI arrives in Phase 4"
          className="flex h-8 w-8 cursor-not-allowed items-center justify-center rounded-sm border border-line bg-s2 text-[14px] text-accent-text opacity-60"
        >
          ✦
        </button>
      </div>
    </header>
  );
}
