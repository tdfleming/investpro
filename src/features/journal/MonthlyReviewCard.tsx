// The Journal's "Monthly review" card (UI_SPEC §10.8, N6-02). It costs the user money, so only
// "Review {Month}" and "Refresh" ask for it. Like Today's brief it lives in the coach store: it
// keeps arriving on another screen, and goes away when the account, the kind of money or the
// mode changes. It covers the money in use, whatever the filter shows.
import { useQueryClient } from "@tanstack/react-query";
import { useId, useMemo, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { Button, Card, ErrorState, Field, RichText, Select, Skeleton } from "../../components";
import { fmtMoney } from "../../lib/format";
import { toAppError, type CoachStatus, type JournalEntry, type Money } from "../../lib/types";
import { SETTINGS_PATH } from "../coach/CoachGate";
import { Answer, CoachOff, Disclaimer, TurnEnd, Working } from "../coach/CoachParts";
import { isRunning, useCoachStore } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { askMonthlyReview, useCoachStatus } from "../coach/queries";
import { useModeStore } from "../shell/modeStore";
import { fmtEntryDate, JOURNAL_COPY } from "./copy";
import { finishedMonths, monthName } from "./months";

const COPY = JOURNAL_COPY.review;

export function MonthlyReviewCard({
  entries,
  filter,
}: {
  /** The entries the page has loaded. */
  entries: readonly JournalEntry[];
  filter: "all" | Money;
}) {
  const status = useCoachStatus();
  const money = useModeStore((s) => s.state?.money);
  return (
    <Card title={COPY.title} data-testid="monthly-review">
      {status.isPending ? (
        <div className="flex flex-col gap-3" aria-busy="true">
          <Skeleton w="80%" h={14} />
          <Skeleton w={120} h={32} />
        </div>
      ) : !status.data ? (
        <ErrorState error={toAppError(status.error)} onRetry={() => void status.refetch()} />
      ) : !status.data.enabled ? (
        <div className="flex flex-col gap-3">
          <CoachOff text={COPY.off} size="sm" />
          <Disclaimer />
        </div>
      ) : (
        money && <Review status={status.data} money={money} entries={entries} filter={filter} />
      )}
    </Card>
  );
}

function Review({
  status,
  money,
  entries,
  filter,
}: {
  status: CoachStatus;
  money: Money;
  entries: readonly JournalEntry[];
  filter: "all" | Money;
}) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const id = useId();
  const box = useRef<HTMLDivElement>(null);
  const review = useCoachStore((s) => s.review);
  const [picked, setPicked] = useState<string | null>(null);
  const reviewRunning = review !== null && isRunning(review);

  const months = useMemo(() => {
    const list = finishedMonths(entries, money);
    // A review on its way stays reachable (and stoppable) whatever the filter shows.
    if (reviewRunning && review.month && !list.includes(review.month)) {
      return [review.month, ...list].sort().reverse();
    }
    return list;
  }, [entries, money, reviewRunning, review]);

  const month = reviewRunning
    ? (review.month ?? null)
    : picked !== null && months.includes(picked)
      ? picked
      : review?.month && months.includes(review.month)
        ? review.month
        : (months[0] ?? null);

  const mine = review !== null && review.month === month ? review : null;
  const running = mine !== null && isRunning(mine);
  const answer = mine?.answer ?? null;
  // The filter shows only the other kind of money: none of the review's months are listed.
  const otherShown = filter !== "all" && filter !== money;
  const streamed = mine !== null && mine.text !== "" && (running || !answer);

  function ask() {
    if (month === null) return;
    void askMonthlyReview(queryClient, month, answer);
    // The button goes away while the review is written: keep focus in the card.
    box.current?.focus();
  }

  return (
    <div
      ref={box}
      tabIndex={-1}
      aria-busy={running}
      className="flex flex-col items-stretch gap-3 outline-none"
    >
      {filter !== money && (
        <p className="text-[13px] text-text-2">
          {COPY.scope(money)}
          {otherShown && ` ${COPY.showMine(money)}`}
        </p>
      )}
      {months.length === 0 && !otherShown && <p className="text-[14px] text-text-2">{COPY.none}</p>}
      {months.length > 0 && (
        <Field label={COPY.month} id={`${id}-month`} className="max-w-[240px]">
          <Select
            value={month ?? ""}
            disabled={running}
            onChange={(e) => setPicked(e.target.value)}
            options={months.map((m) => ({ value: m, label: monthName(m) }))}
          />
        </Field>
      )}
      {streamed ? (
        <>
          <RichText className="max-w-[72ch]" text={mine.text} streaming />
          <Disclaimer />
        </>
      ) : (
        answer &&
        month && (
          <>
            <p className="text-[12px] text-muted">
              {COPY.prepared(monthName(month), fmtEntryDate(answer.asOf))}
            </p>
            <Answer answer={answer} />
          </>
        )
      )}
      {mine && running && <Working key={mine.id} turn={mine} />}
      {mine && !running && <TurnEnd turn={mine} />}
      {status.capReached && (
        <div className="flex flex-col items-start gap-2">
          {/* An error already says it. */}
          {mine?.phase !== "error" && (
            <p role="status" className="text-[13px] text-live">
              {COACH_COPY.capReached(fmtMoney(status.cap))}
            </p>
          )}
          <Button size="sm" onClick={() => navigate(SETTINGS_PATH)}>
            {COACH_COPY.openSettings}
          </Button>
        </div>
      )}
      {!running && month !== null && (
        <div>
          {answer ? (
            <Button
              size="sm"
              variant="ghost"
              title={COPY.refreshHint}
              disabled={status.capReached}
              onClick={ask}
            >
              {COACH_COPY.refresh}
            </Button>
          ) : (
            // Also at the limit: a review stored earlier is still free, and Rust knows.
            <Button size="sm" onClick={ask}>
              {COPY.ask(monthName(month))}
            </Button>
          )}
        </div>
      )}
      {!answer && !streamed && <Disclaimer />}
    </div>
  );
}
