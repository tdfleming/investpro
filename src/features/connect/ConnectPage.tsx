import { useState, type FormEvent } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import logoUrl from "../../assets/logo.svg";
import { parseJwtExpiryDate } from "../../lib/format";
import { connectAccount, setKeyFilePassphrase } from "../../lib/ipc";
import { toAppError, type AppError } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";

function BrandHeader() {
  return (
    <div className="mb-6 flex items-center justify-center gap-2.5">
      <img src={logoUrl} alt="" width={28} height={28} className="h-7 w-7" />
      <span className="text-[20px] leading-none font-extrabold tracking-[-0.02em]">
        <span className="text-text">Invest</span>
        <span className="text-accent-text">Pro</span>
      </span>
    </div>
  );
}

function BuildFooter() {
  const buildInfo = useSessionStore((s) => s.buildInfo);
  if (!buildInfo) return null;

  const isMock = buildInfo.build === "mock";
  return (
    <div className="mt-6 flex items-center justify-between gap-2 border-t border-line-soft pt-4 text-[12px] text-muted">
      <div className="flex items-center gap-2">
        <span
          className={[
            "rounded-sm px-2 py-0.5 font-semibold tracking-[0.04em] uppercase",
            isMock ? "bg-accent-soft text-accent-text" : "bg-live-soft text-live-text",
          ].join(" ")}
        >
          {isMock ? "MOCK BUILD" : "PRODUCTION"}
        </span>
        <span className="font-num tabular-nums text-text-2">{buildInfo.host}</span>
      </div>
      <span>Set per build, not editable</span>
    </div>
  );
}

export const KEEP_CURRENT_KEY = "Keep the current key";

/** `/connect` — paste and validate a ClearStreet API key (UI_SPEC §5.1). */
export function ConnectPage() {
  const navigate = useNavigate();
  const location = useLocation();
  const session = useSessionStore((s) => s.session);
  const setSession = useSessionStore((s) => s.setSession);
  // Replacing a key while connected (Settings → "Replace API key…", key-expiry banner):
  // offer a way back without pasting. Live trading stays off (it was turned off first).
  const from: unknown = (location.state as { from?: unknown } | null)?.from;
  const backTo = typeof from === "string" && from.startsWith("/") ? from : "/portfolio";
  const [apiKey, setApiKey] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<AppError | null>(null);

  const expiryDate = apiKey.trim() ? parseJwtExpiryDate(apiKey) : null;

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (!apiKey.trim()) {
      setError({ kind: "validation", message: "Paste your API key." });
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const next = await connectAccount(apiKey);
      setApiKey("");
      setSession(next);
      if (next.state === "needs_passphrase") {
        navigate("/connect/passphrase", { replace: true });
      } else if (next.state === "connected") {
        navigate("/portfolio", { replace: true });
      }
    } catch (err) {
      setError(toAppError(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <main className="flex min-h-full items-center justify-center bg-bg p-6">
      <div className="w-full max-w-[480px]">
        <BrandHeader />

        <section className="rounded-lg border border-line bg-s1 p-8">
          <h1 className="text-[22px] font-bold text-text">Connect your ClearStreet account</h1>
          <p className="mt-2 text-[14px] leading-relaxed text-text-2">
            Paste the API key from your ClearStreet dashboard. It&apos;s stored in your system
            keychain and never shown again or sent anywhere except ClearStreet.
          </p>

          <form onSubmit={(e) => void handleSubmit(e)} className="mt-6 flex flex-col gap-4">
            <div className="flex flex-col gap-1.5">
              <label htmlFor="api-key" className="text-[12px] font-semibold text-muted">
                API key
              </label>
              <input
                id="api-key"
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={apiKey}
                disabled={submitting}
                onChange={(e) => {
                  setApiKey(e.target.value);
                  if (error) setError(null);
                }}
                aria-invalid={error !== null}
                className={[
                  "h-11 w-full rounded-sm border bg-bg px-3 font-num text-[14px] text-text placeholder:text-muted",
                  error ? "border-loss" : "border-line",
                ].join(" ")}
              />
              {expiryDate && (
                <p className="text-[12px] text-muted">Expires {expiryDate} (read from the key)</p>
              )}
            </div>

            {error && (
              <div
                role="alert"
                className="rounded-md border border-loss-line bg-loss-soft px-3.5 py-2.5 text-[13px] text-loss-text"
              >
                <p>{error.message}</p>
                {error.requestId && (
                  <p className="mt-1 font-num text-[12px] text-muted">
                    Request ID: {error.requestId}
                  </p>
                )}
              </div>
            )}

            <button
              type="submit"
              disabled={submitting}
              className="mt-1 h-11 w-full rounded-sm bg-accent px-4 text-[14px] font-semibold text-white hover:opacity-95 disabled:opacity-60"
            >
              {submitting ? "Connecting…" : "Connect"}
            </button>
            {session?.state === "connected" && (
              <button
                type="button"
                disabled={submitting}
                onClick={() => navigate(backTo)}
                className="self-center text-[13px] font-medium text-accent-text hover:underline disabled:opacity-60"
              >
                {KEEP_CURRENT_KEY}
              </button>
            )}
          </form>

          <BuildFooter />
        </section>
      </div>
    </main>
  );
}

/** `/connect/passphrase` — Linux encrypted-file fallback passphrase setup (UI_SPEC §5.1b). */
export function PassphrasePage() {
  const navigate = useNavigate();
  const setSession = useSessionStore((s) => s.setSession);
  const [passphrase, setPassphrase] = useState("");
  const [confirm, setConfirm] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (passphrase.length < 10) {
      setError("Use at least 10 characters.");
      return;
    }
    if (passphrase !== confirm) {
      setError("Passphrases don't match.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const next = await setKeyFilePassphrase(passphrase);
      setPassphrase("");
      setConfirm("");
      setSession(next);
      if (next.state === "connected") {
        navigate("/portfolio", { replace: true });
      }
    } catch (err) {
      const appErr = toAppError(err);
      setError(appErr.details?.passphrase ?? appErr.message);
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <main className="flex min-h-full items-center justify-center bg-bg p-6">
      <div className="w-full max-w-[480px]">
        <BrandHeader />

        <section className="rounded-lg border border-line bg-s1 p-8">
          <h1 className="text-[22px] font-bold text-text">Protect your key</h1>
          <p className="mt-2 text-[14px] leading-relaxed text-text-2">
            No system keychain was found, so your key will be saved in an encrypted file. Choose a
            passphrase; you&apos;ll enter it each time InvestPro starts.
          </p>

          <form onSubmit={(e) => void handleSubmit(e)} className="mt-6 flex flex-col gap-4">
            <div className="flex flex-col gap-1.5">
              <label htmlFor="new-passphrase" className="text-[12px] font-semibold text-muted">
                Passphrase
              </label>
              <input
                id="new-passphrase"
                type="password"
                autoComplete="new-password"
                value={passphrase}
                disabled={submitting}
                onChange={(e) => {
                  setPassphrase(e.target.value);
                  if (error) setError(null);
                }}
                aria-invalid={error !== null}
                className={[
                  "h-11 w-full rounded-sm border bg-bg px-3 text-[14px] text-text",
                  error ? "border-loss" : "border-line",
                ].join(" ")}
              />
            </div>

            <div className="flex flex-col gap-1.5">
              <label htmlFor="confirm-passphrase" className="text-[12px] font-semibold text-muted">
                Confirm passphrase
              </label>
              <input
                id="confirm-passphrase"
                type="password"
                autoComplete="new-password"
                value={confirm}
                disabled={submitting}
                onChange={(e) => {
                  setConfirm(e.target.value);
                  if (error) setError(null);
                }}
                aria-invalid={error !== null}
                className={[
                  "h-11 w-full rounded-sm border bg-bg px-3 text-[14px] text-text",
                  error ? "border-loss" : "border-line",
                ].join(" ")}
              />
            </div>

            {error && (
              <div
                role="alert"
                className="rounded-md border border-loss-line bg-loss-soft px-3.5 py-2.5 text-[13px] text-loss-text"
              >
                {error}
              </div>
            )}

            <button
              type="submit"
              disabled={submitting}
              className="mt-1 h-11 w-full rounded-sm bg-accent px-4 text-[14px] font-semibold text-white hover:opacity-95 disabled:opacity-60"
            >
              {submitting ? "Saving…" : "Save key"}
            </button>
          </form>

          <BuildFooter />
        </section>
      </div>
    </main>
  );
}
