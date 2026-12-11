// What to show where a coach feature would be when it can't be used: not set up yet, or over
// the month's limit. The rest of the screen never waits for it.
import type { ReactNode } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { Button, ErrorState, Skeleton } from "../../components";
import { fmtMoney } from "../../lib/format";
import { toAppError } from "../../lib/types";
import { COACH_COPY } from "./copy";
import { useCoachStatus } from "./queries";

export const CONSENT_PATH = "/coach/consent";
export const SETTINGS_PATH = "/settings#coach";

/** Goes to the consent screen, which comes back to this screen after. */
export function SetUpCoachButton({ variant }: { variant?: "primary" | "secondary" }) {
  const navigate = useNavigate();
  const { pathname } = useLocation();
  if (pathname === CONSENT_PATH) return null;
  return (
    <Button variant={variant} onClick={() => navigate(CONSENT_PATH, { state: { from: pathname } })}>
      {COACH_COPY.setUp}
    </Button>
  );
}

export function CapReached({ cap }: { cap: string }) {
  const navigate = useNavigate();
  return (
    <div className="flex flex-col items-start gap-2" role="status">
      <p className="text-[13px] text-live">{COACH_COPY.capReached(fmtMoney(cap))}</p>
      <Button size="sm" onClick={() => navigate(SETTINGS_PATH)}>
        {COACH_COPY.openSettings}
      </Button>
    </div>
  );
}

/** `children` only while the coach can answer; `off` says what it would do here. */
export function CoachGate({ off, children }: { off: string; children: ReactNode }) {
  const status = useCoachStatus();
  if (status.data?.enabled) {
    return status.data.capReached ? <CapReached cap={status.data.cap} /> : children;
  }
  if (status.data) {
    return (
      <div className="flex flex-col items-start gap-3">
        <p className="text-[14px] text-text-2">{off}</p>
        <SetUpCoachButton />
      </div>
    );
  }
  if (status.isError) {
    return <ErrorState error={toAppError(status.error)} onRetry={() => void status.refetch()} />;
  }
  return <Skeleton w="60%" h={20} />;
}
