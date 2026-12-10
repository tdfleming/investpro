// First run (UI_SPEC §10.2): in Guided mode, after the first `connected` session with no
// saved profile (`profile_get` → null), open `/welcome` once per app run. The safety tour
// (§6.4) waits until that check is done and the user has left `/welcome`.
//
// "Skip for now" saves nothing: Today shows "Finish your plan" while `plan_get` has no
// accepted plan (`needsPlan` in ../plan/queries.ts).
import { useEffect } from "react";
import { useNavigate } from "react-router-dom";
import { create } from "zustand";
import { profileGet } from "../../lib/ipc";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";

type FirstRunStore = {
  /** The profile check has run (or failed) in this app run. */
  checked: boolean;
  /** The welcome flow is on screen. */
  inWelcome: boolean;
  setChecked: () => void;
  setInWelcome: (on: boolean) => void;
  reset: () => void;
};

export const useFirstRunStore = create<FirstRunStore>((set) => ({
  checked: false,
  inWelcome: false,
  setChecked: () => set({ checked: true }),
  setInWelcome: (inWelcome) => set({ inWelcome }),
  reset: () => set({ checked: false, inWelcome: false }),
}));

/** True while the safety tour should wait for the first-run flow (Guided only). */
export function useFirstRunHoldsTour(): boolean {
  const guided = useModeStore((s) => s.state?.mode === "guided");
  const checked = useFirstRunStore((s) => s.checked);
  const inWelcome = useFirstRunStore((s) => s.inWelcome);
  return guided && (!checked || inWelcome);
}

/** Mount once inside the shell: sends a new Guided user to `/welcome`. */
export function useFirstRunRedirect(): void {
  const navigate = useNavigate();
  const guided = useModeStore((s) => s.state?.mode === "guided");
  const connected = useSessionStore((s) => s.session?.state === "connected");
  const checked = useFirstRunStore((s) => s.checked);
  const setChecked = useFirstRunStore((s) => s.setChecked);

  useEffect(() => {
    if (!guided || !connected || checked) return;
    let active = true;
    void Promise.resolve()
      .then(() => profileGet())
      .then((profile) => {
        if (!active) return;
        setChecked();
        if (profile === null) navigate("/welcome", { replace: true });
      })
      .catch(() => {
        // Can't tell: don't force the flow; the user can still reach `/plan`.
        if (active) setChecked();
      });
    return () => {
      active = false;
    };
  }, [guided, connected, checked, setChecked, navigate]);
}
