// Today's brief (UI_SPEC §10.3 item 2). It costs the user money, so only "Get today's brief" and
// "Refresh" ask for it. The brief itself is in the coach store: it keeps arriving while the user
// is on another screen, and goes away when the account, the kind of money or the mode changes.
import { useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { useNavigate } from "react-router-dom";
import { Button, Card, ErrorState, RichText, Skeleton } from "../../components";
import { fmtMoney, fmtTime } from "../../lib/format";
import { toAppError, type CoachStatus } from "../../lib/types";
import { SETTINGS_PATH } from "../coach/CoachPanel";
import { Answer, CoachOff, Disclaimer, TurnEnd, Working } from "../coach/CoachParts";
import { isRunning, useCoachStore } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { askBrief, useCoachStatus } from "../coach/queries";
import { isNewYorkToday } from "../orders/orderFormat";
import { TODAY_COPY } from "./copy";

export function BriefCard() {
  const status = useCoachStatus();
  return (
    <Card title={TODAY_COPY.brief.title} data-testid="brief">
      {status.isPending ? (
        <div className="flex flex-col gap-3" aria-busy="true">
          <Skeleton w="80%" h={14} />
          <Skeleton w={120} h={32} />
        </div>
      ) : !status.data ? (
        <ErrorState error={toAppError(status.error)} onRetry={() => void status.refetch()} />
      ) : status.data.enabled ? (
        <Brief status={status.data} />
      ) : (
        <div className="flex flex-col gap-3">
          <CoachOff text={TODAY_COPY.brief.off} size="sm" />
          <Disclaimer />
        </div>
      )}
    </Card>
  );
}

function Brief({ status }: { status: CoachStatus }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const brief = useCoachStore((s) => s.brief);
  const box = useRef<HTMLDivElement>(null);
  const running = brief !== null && isRunning(brief);
  // The app may have been open since yesterday.
  const answer = brief?.answer && isNewYorkToday(brief.answer.asOf) ? brief.answer : null;
  const streamed = brief !== null && brief.text !== "" && (running || !answer);

  function ask() {
    void askBrief(queryClient, answer);
    // The button goes away while the brief is written: keep focus in the card.
    box.current?.focus();
  }

  return (
    <div
      ref={box}
      tabIndex={-1}
      aria-busy={running}
      className="flex flex-col items-stretch gap-3 outline-none"
    >
      {streamed ? (
        <>
          <RichText className="max-w-[72ch]" text={brief.text} streaming />
          <Disclaimer />
        </>
      ) : (
        answer && (
          <>
            <p className="text-[12px] text-muted">
              {COACH_COPY.briefPrepared(fmtTime(answer.asOf).slice(0, 5))}
            </p>
            <Answer answer={answer} />
          </>
        )
      )}
      {brief && running && <Working key={brief.id} turn={brief} />}
      {brief && !running && <TurnEnd turn={brief} />}
      {status.capReached && (
        <div className="flex flex-col items-start gap-2">
          {/* An error already says it. */}
          {brief?.phase !== "error" && (
            <p role="status" className="text-[13px] text-live">
              {COACH_COPY.capReached(fmtMoney(status.cap))}
            </p>
          )}
          <Button size="sm" onClick={() => navigate(SETTINGS_PATH)}>
            {COACH_COPY.openSettings}
          </Button>
        </div>
      )}
      {!running && (
        <div>
          {answer ? (
            <Button
              size="sm"
              variant="ghost"
              title={COACH_COPY.briefRefreshHint}
              disabled={status.capReached}
              onClick={ask}
            >
              {COACH_COPY.refresh}
            </Button>
          ) : (
            // Also at the limit: a brief stored today is still free, and Rust knows.
            <Button size="sm" onClick={ask}>
              {COACH_COPY.getBrief}
            </Button>
          )}
        </div>
      )}
      {!answer && !streamed && <Disclaimer />}
    </div>
  );
}
