// Settings → About (UI_SPEC §5.10, task P8-03): version, build profile and "Open logs
// folder". Rust picks the folder (`open_logs_folder` takes no arguments) and opens it; the
// webview has no opener permission.
import { useState } from "react";
import { Button } from "../../components";
import { openLogsFolder } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";

export const ABOUT_CARD_TITLE = "About";
export const OPEN_LOGS_BUTTON = "Open logs folder";
export const LOGS_HINT =
  "Log files from the last 7 days. They help with troubleshooting and never include your API key.";
export const buildLine = (build: "mock" | "prod", host: string) =>
  `${build === "prod" ? "Production" : "Mock build"} · ${host}`;

export function AboutSettings() {
  const buildInfo = useSessionStore((s) => s.buildInfo);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function openLogs() {
    setError(null);
    setBusy(true);
    try {
      await openLogsFolder();
    } catch (e) {
      setError(toAppError(e).message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-3">
      {buildInfo && (
        <dl className="flex flex-col gap-2">
          <div className="flex items-baseline justify-between gap-4 text-[14px]">
            <dt className="text-muted">Version</dt>
            <dd className="font-num text-text tabular-nums">{buildInfo.version}</dd>
          </div>
          <div className="flex items-baseline justify-between gap-4 text-[14px]">
            <dt className="text-muted">Build</dt>
            <dd className="font-num text-text tabular-nums">
              {buildLine(buildInfo.build, buildInfo.host)}
            </dd>
          </div>
        </dl>
      )}
      <div className="flex flex-col gap-1">
        <div>
          <Button onClick={() => void openLogs()} disabled={busy} aria-describedby="logs-hint">
            {OPEN_LOGS_BUTTON}
          </Button>
        </div>
        <p id="logs-hint" className="text-[12px] text-muted">
          {LOGS_HINT}
        </p>
      </div>
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}
