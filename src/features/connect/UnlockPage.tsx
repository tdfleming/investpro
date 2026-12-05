import { useEffect, useState, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";
import logoUrl from "../../assets/logo.svg";
import { forgetKey, unlockKeyFile } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";

/** `/unlock` — Linux encrypted-file unlock screen (UI_SPEC §5.2). */
export function UnlockPage() {
  const navigate = useNavigate();
  const setSession = useSessionStore((s) => s.setSession);
  const [passphrase, setPassphrase] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [forgetting, setForgetting] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [retryInSeconds, setRetryInSeconds] = useState<number>(0);

  useEffect(() => {
    if (retryInSeconds <= 0) return;
    const timer = window.setInterval(() => {
      setRetryInSeconds((prev) => (prev <= 1 ? 0 : prev - 1));
    }, 1000);
    return () => window.clearInterval(timer);
  }, [retryInSeconds]);

  const isLockedOut = retryInSeconds > 0;

  async function handleSubmit(e: FormEvent) {
    e.preventDefault();
    if (isLockedOut) return;
    setSubmitting(true);
    setErrorMessage(null);
    try {
      const next = await unlockKeyFile(passphrase);
      setPassphrase("");
      setSession(next);
      if (next.state === "connected") {
        navigate("/portfolio", { replace: true });
      } else if (next.state === "expired") {
        navigate("/connect", { replace: true });
      }
    } catch (err) {
      const appErr = toAppError(err);
      const retryRaw = appErr.details?.retryInSeconds;
      const secs = retryRaw ? Number.parseInt(retryRaw, 10) : 0;
      if (Number.isFinite(secs) && secs > 0) {
        setRetryInSeconds(secs);
        setErrorMessage(null);
      } else {
        setErrorMessage(appErr.message);
      }
    } finally {
      setSubmitting(false);
    }
  }

  async function handleForgot() {
    setForgetting(true);
    setErrorMessage(null);
    try {
      const next = await forgetKey();
      setSession(next);
      navigate("/connect", { replace: true });
    } catch (err) {
      const appErr = toAppError(err);
      // User pressed the safe button in the native confirm dialog: stay on Unlock.
      if (appErr.kind !== "cancelled_by_user") {
        setErrorMessage(appErr.message);
      }
    } finally {
      setForgetting(false);
    }
  }

  const displayedError = isLockedOut
    ? `Too many tries. Try again in ${retryInSeconds} s.`
    : errorMessage;

  return (
    <main className="flex min-h-full items-center justify-center bg-bg p-6">
      <div className="w-full max-w-[480px]">
        <div className="mb-6 flex items-center justify-center gap-2.5">
          <img src={logoUrl} alt="" width={28} height={28} className="h-7 w-7" />
          <span className="text-[20px] leading-none font-extrabold tracking-[-0.02em]">
            <span className="text-text">Invest</span>
            <span className="text-accent-text">Pro</span>
          </span>
        </div>

        <section className="rounded-lg border border-line bg-s1 p-8">
          <h1 className="text-[22px] font-bold text-text">Unlock your key</h1>
          <p className="mt-2 text-[14px] leading-relaxed text-text-2">
            No system keychain was found, so your key is in an encrypted file. This is weaker than a
            keychain; installing GNOME Keyring or KWallet is safer.
          </p>

          <form onSubmit={(e) => void handleSubmit(e)} className="mt-6 flex flex-col gap-4">
            <div className="flex flex-col gap-1.5">
              <label htmlFor="unlock-passphrase" className="text-[12px] font-semibold text-muted">
                Passphrase
              </label>
              <input
                id="unlock-passphrase"
                type="password"
                autoComplete="current-password"
                value={passphrase}
                disabled={submitting || isLockedOut}
                onChange={(e) => {
                  setPassphrase(e.target.value);
                  if (errorMessage) setErrorMessage(null);
                }}
                aria-invalid={displayedError !== null}
                className={[
                  "h-11 w-full rounded-sm border bg-bg px-3 text-[14px] text-text disabled:opacity-60",
                  displayedError ? "border-loss" : "border-line",
                ].join(" ")}
              />
            </div>

            {displayedError && (
              <div
                role="alert"
                className="rounded-md border border-loss-line bg-loss-soft px-3.5 py-2.5 text-[13px] text-loss-text"
              >
                {displayedError}
              </div>
            )}

            <button
              type="submit"
              disabled={submitting || isLockedOut}
              className="mt-1 h-11 w-full rounded-sm bg-accent px-4 text-[14px] font-semibold text-white hover:opacity-95 disabled:opacity-60"
            >
              {submitting ? "Unlocking…" : "Unlock"}
            </button>
          </form>

          <div className="mt-5 flex justify-center">
            <button
              type="button"
              disabled={forgetting}
              onClick={() => void handleForgot()}
              className="text-[13px] font-medium text-accent-text hover:underline disabled:opacity-60"
            >
              Forgot passphrase
            </button>
          </div>
        </section>
      </div>
    </main>
  );
}
