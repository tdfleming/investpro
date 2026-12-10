// Settings → Account (UI_SPEC §5.10, task P8-03): the connected account, "Replace API
// key…" and "Disconnect". The key itself never reaches the UI.
//
// - Replace: turns live trading off at once (`set_live_trading(false)`, no dialog), then
//   opens /connect. Pasting a key there is the existing replace flow (`connect_account`
//   forces live trading off again and drops previews before validating the new key).
// - Disconnect: `forget_key`. Rust raises the native confirm; confirming deletes the saved
//   key, stops the pollers and turns live trading off (session → no_key), and the app
//   returns to /connect. The safe button changes nothing.
import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Button } from "../../components";
import { balancesKey } from "../../lib/events";
import { daysUntil } from "../../lib/format";
import { forgetKey, getBalances, listAccounts, setLiveTrading } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { accountOptionLabel } from "../shell/AccountPicker";
import { useSessionStore } from "../shell/sessionStore";

export const ACCOUNT_CARD_TITLE = "Account";
export const REPLACE_BUTTON = "Replace API key…";
export const DISCONNECT_BUTTON = "Disconnect";
export const ACCOUNT_HINT =
  "Replacing or disconnecting the key turns live trading off. Disconnect deletes the saved key from this computer after you confirm.";
export const NOT_CONNECTED = "Not connected.";
export const BUILD_LABEL = { mock: "Mock build", prod: "Production" } as const;

export const keyExpiryLine = (iso: string, now: number = Date.now()) => {
  const days = daysUntil(iso, now);
  if (days === null) return iso;
  return `${iso.slice(0, 10)} (in ${days} ${days === 1 ? "day" : "days"})`;
};

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex items-baseline justify-between gap-4 text-[14px]">
      <dt className="text-muted">{label}</dt>
      <dd className="text-right text-text">{children}</dd>
    </div>
  );
}

export function AccountSettings() {
  const session = useSessionStore((s) => s.session);
  const setSession = useSessionStore((s) => s.setSession);
  const buildInfo = useSessionStore((s) => s.buildInfo);
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [busy, setBusy] = useState<"replace" | "disconnect" | null>(null);
  const [error, setError] = useState<string | null>(null);

  const connected = session?.state === "connected" ? session : null;
  const selectedId = connected?.selectedAccountId;
  const accounts = useQuery({
    queryKey: ["accounts"],
    queryFn: listAccounts,
    enabled: connected !== null,
  });
  const balances = useQuery({
    queryKey: balancesKey(selectedId),
    queryFn: getBalances,
    enabled: selectedId !== undefined,
  });

  async function replace() {
    setError(null);
    setBusy("replace");
    try {
      await setLiveTrading(false);
      navigate("/connect", { state: { from: "/settings" } });
    } catch (e) {
      setError(toAppError(e).message);
      setBusy(null);
    }
  }

  async function disconnect() {
    setError(null);
    setBusy("disconnect");
    try {
      const next = await forgetKey();
      // Nothing cached belongs to the next key.
      queryClient.clear();
      setSession(next);
    } catch (e) {
      const err = toAppError(e);
      if (err.kind !== "cancelled_by_user") setError(err.message);
      setBusy(null);
    }
  }

  return (
    <div className="flex flex-col gap-3">
      {connected && selectedId !== undefined ? (
        <dl className="flex flex-col gap-2">
          <Row label="Connected account">
            <span className="font-num tabular-nums">
              {accountOptionLabel(
                selectedId,
                balances.data,
                accounts.data?.find((a) => a.id === selectedId),
              )}
            </span>
          </Row>
          <Row label="Host">
            <span className="font-num tabular-nums">{connected.host}</span>
            {buildInfo && <span className="ml-2 text-muted">{BUILD_LABEL[buildInfo.build]}</span>}
          </Row>
          {connected.keyExpiresAt && (
            <Row label="Key expires">
              <span className="font-num tabular-nums">{keyExpiryLine(connected.keyExpiresAt)}</span>
            </Row>
          )}
        </dl>
      ) : (
        <p className="text-[14px] text-text-2">{NOT_CONNECTED}</p>
      )}
      <div className="flex flex-wrap gap-2">
        <Button
          onClick={() => void replace()}
          disabled={busy !== null}
          aria-describedby="account-hint"
        >
          {REPLACE_BUTTON}
        </Button>
        <Button
          onClick={() => void disconnect()}
          disabled={busy !== null}
          aria-describedby="account-hint"
        >
          {DISCONNECT_BUTTON}
        </Button>
      </div>
      <p id="account-hint" className="text-[12px] text-muted">
        {ACCOUNT_HINT}
      </p>
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}
