// Settings → Updates (UI_SPEC §5.10, task P7-01): current version and a manual "Check for
// updates". Installing goes through Rust's install guard (nothing being sent, native
// confirm, live trading off) and restarts the app. Nothing here checks or installs by
// itself.
import { useState } from "react";
import { Button } from "../../components";
import { checkForUpdate, installUpdate, type UpdateCheck } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";

export const UPDATES_CARD_TITLE = "Updates";
export const CHECK_BUTTON = "Check for updates";
export const CHECKING = "Checking…";
export const INSTALL_BUTTON = "Install and restart…";
export const INSTALLING = "Downloading and installing. Confirm in the dialog.";
export const UP_TO_DATE = "You're on the latest version.";
export const RELEASE_ONLY = "Updates are only available in release builds.";
export const INSTALL_HINT =
  "Installing turns live trading off and restarts InvestPro. It waits until no order change is being sent.";
export const INSTALL_CANCELLED = "Cancelled. Nothing was installed.";

export const versionLine = (version: string, build: string) =>
  `InvestPro ${version} (${build} build)`;
export const availableLine = (version: string) => `InvestPro ${version} is available.`;

type Status =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "checked"; result: UpdateCheck }
  | { kind: "installing"; result: UpdateCheck };

export function UpdateSettings() {
  const buildInfo = useSessionStore((s) => s.buildInfo);
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);

  const check = async () => {
    setError(null);
    setNote(null);
    setStatus({ kind: "checking" });
    try {
      setStatus({ kind: "checked", result: await checkForUpdate() });
    } catch (e) {
      setError(toAppError(e).message);
      setStatus({ kind: "idle" });
    }
  };

  const install = async (result: UpdateCheck) => {
    if (!result.version) return;
    setError(null);
    setNote(null);
    setStatus({ kind: "installing", result });
    try {
      // On success the app restarts, so there is nothing to show afterwards.
      await installUpdate(result.version);
    } catch (e) {
      const err = toAppError(e);
      if (err.kind === "cancelled_by_user") setNote(INSTALL_CANCELLED);
      else setError(err.message);
      setStatus({ kind: "checked", result });
    }
  };

  const isMock = buildInfo?.build === "mock";
  const result = status.kind === "checked" || status.kind === "installing" ? status.result : null;
  const busy = status.kind === "checking" || status.kind === "installing";

  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-4">
        <p className="text-[14px] text-text-2">
          {buildInfo ? versionLine(buildInfo.version, buildInfo.build) : "InvestPro"}
        </p>
        {!isMock && (
          <Button onClick={() => void check()} disabled={busy}>
            {status.kind === "checking" ? CHECKING : CHECK_BUTTON}
          </Button>
        )}
      </div>
      {isMock && <p className="text-[13px] text-muted">{RELEASE_ONLY}</p>}
      <div role="status" className="flex flex-col gap-2">
        {result && !result.available && <p className="text-[14px] text-text">{UP_TO_DATE}</p>}
        {result?.available && result.version && (
          <>
            <p className="text-[14px] font-semibold text-text">
              {availableLine(result.version)}
              {result.date && (
                <span className="ml-2 font-normal text-muted">{result.date.slice(0, 10)}</span>
              )}
            </p>
            {result.notes && (
              <p className="whitespace-pre-wrap text-[13px] text-text-2">{result.notes}</p>
            )}
          </>
        )}
        {status.kind === "installing" && <p className="text-[13px] text-text-2">{INSTALLING}</p>}
        {note && <p className="text-[13px] text-muted">{note}</p>}
      </div>
      {result?.available && result.version && (
        <div className="flex flex-col gap-1">
          <div>
            <Button
              onClick={() => void install(result)}
              disabled={busy}
              aria-describedby="install-update-hint"
            >
              {INSTALL_BUTTON}
            </Button>
          </div>
          <p id="install-update-hint" className="text-[12px] text-muted">
            {INSTALL_HINT}
          </p>
        </div>
      )}
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}
