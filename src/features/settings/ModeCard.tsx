// Settings → Mode (UI_SPEC §10.11, task N1-07). Rust decides everything (IPC.md
// `commands/mode.rs`): the first Pro unlock needs an accepted plan and the Pro check (N-8);
// after that (`proUnlockedAt` set) a plain "Switch to Pro mode" button. Either way Rust
// raises the native "Turn on Pro mode?" dialog; real money raises "Use real money?". The card shows the
// state Rust returns; the `mode-changed` event then routes to the new mode's home.
import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { Button } from "../../components";
import { modeSetGuided, modeSetMoney, modeSetPro } from "../../lib/ipc";
import { toAppError, type ModeState } from "../../lib/types";
import { useModeStore } from "../shell/modeStore";

export const MODE_CARD_TITLE = "Mode";
/** `/settings#mode`: the top-bar mode chip opens this card. */
export const MODE_ANCHOR = "mode";
export const PRO_CHECK_PATH = "/settings/pro-check";

export const MODE_COPY = {
  guided: (money: ModeState["money"]) => `You're in Guided mode with ${money} money.`,
  pro: "You're in Pro mode.",
  useReal: "Use real money…",
  usePractice: "Use practice money",
  turnOnPro: "Turn on Pro mode…",
  // Once Pro has been unlocked (`proUnlockedAt`), switching back needs only the native dialog.
  switchToPro: "Switch to Pro mode",
  backToGuided: "Back to Guided mode",
  takeCheck: "Take the check",
  blocker: {
    plan_not_accepted: "Accept your plan first.",
    check_not_passed: "Pass the Pro mode check first.",
  },
} as const;

type Busy = "money" | "pro" | "guided" | null;

/** Renders nothing until Rust has reported the mode. */
export function ModeCardBody() {
  const state = useModeStore((s) => s.state);
  const setState = useModeStore((s) => s.setState);
  const navigate = useNavigate();
  const [busy, setBusy] = useState<Busy>(null);
  const [error, setError] = useState<string | null>(null);

  if (!state) return null;

  async function run(kind: Exclude<Busy, null>, call: () => Promise<ModeState>) {
    setError(null);
    setBusy(kind);
    try {
      setState(await call());
    } catch (e) {
      const err = toAppError(e);
      // The safe dialog button: nothing changed, nothing to report.
      if (err.kind !== "cancelled_by_user") setError(err.message);
    } finally {
      setBusy(null);
    }
  }

  const errorLine = error && (
    <p role="alert" className="text-[13px] text-loss-text">
      {error}
    </p>
  );

  if (state.mode === "pro") {
    return (
      <div className="flex flex-col gap-3">
        <div className="flex items-center justify-between gap-4">
          <p className="text-[14px] text-text-2">{MODE_COPY.pro}</p>
          <Button disabled={busy !== null} onClick={() => void run("guided", modeSetGuided)}>
            {MODE_COPY.backToGuided}
          </Button>
        </div>
        {errorLine}
      </div>
    );
  }

  const practice = state.money === "practice";
  // After the first unlock Rust reports no blockers; the card shows a plain switch button.
  const unlocked = state.proUnlockedAt !== undefined;
  const blocker = unlocked || state.canTurnOnPro ? undefined : state.proBlockers[0];
  const needsCheck =
    !unlocked && !state.canTurnOnPro && state.proBlockers.includes("check_not_passed");

  return (
    <div className="flex flex-col gap-3">
      <p className="text-[14px] text-text-2">{MODE_COPY.guided(state.money)}</p>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          disabled={busy !== null}
          onClick={() => void run("money", () => modeSetMoney(practice ? "real" : "practice"))}
        >
          {practice ? MODE_COPY.useReal : MODE_COPY.usePractice}
        </Button>
        {unlocked ? (
          <Button disabled={busy !== null} onClick={() => void run("pro", modeSetPro)}>
            {MODE_COPY.switchToPro}
          </Button>
        ) : (
          <Button
            disabled={busy !== null || !state.canTurnOnPro}
            aria-describedby={blocker ? "mode-pro-blocker" : undefined}
            onClick={() => void run("pro", modeSetPro)}
          >
            {MODE_COPY.turnOnPro}
          </Button>
        )}
      </div>
      {blocker && (
        <div className="flex flex-wrap items-center gap-2">
          <p id="mode-pro-blocker" className="text-[13px] text-muted">
            {MODE_COPY.blocker[blocker]}
          </p>
          {needsCheck && (
            <Button variant="ghost" size="sm" onClick={() => navigate(PRO_CHECK_PATH)}>
              {MODE_COPY.takeCheck}
            </Button>
          )}
        </div>
      )}
      {errorLine}
    </div>
  );
}
