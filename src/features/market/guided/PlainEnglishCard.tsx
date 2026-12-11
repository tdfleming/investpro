// "In plain English" on the Guided company page (docs/UI_SPEC.md §10.5). With the coach on:
// its cached summary. With the coach off, or when it fails: ClearStreet's own description, so
// the page never waits on the coach. When it asks for a summary: `useCompanySummary`.
import type { ReactNode } from "react";
import { Button, Card, RichText, Skeleton } from "../../../components";
import { toAppError, type CoachAnswer, type Instrument } from "../../../lib/types";
import { AnsweredBy } from "../../coach/CoachParts";
import { COACH_COPY } from "../../coach/copy";
import { useCoachStatus, useCompanySummary } from "../../coach/queries";
import { useFundamentals } from "../../research/queries";
import { fmtCalendarDate } from "../../today/copy";
import { findBroadFund, useBroadFunds } from "../../today/queries";

export function PlainEnglishCard({ inst }: { inst: Instrument }) {
  const status = useCoachStatus();
  const fund = findBroadFund(useBroadFunds().data, inst.id, inst.symbol);
  const on = status.data?.enabled === true;
  return (
    <Card title={COACH_COPY.companyTitle} data-testid="plain-english">
      <div className="flex flex-col gap-3">
        {fund && <p className="text-[14px] text-text">{COACH_COPY.whatItIs(fund.whatItIs)}</p>}
        {status.isPending ? (
          <Loading />
        ) : on ? (
          <Summary key={inst.id} instrumentId={inst.id} isFund={fund !== undefined} />
        ) : (
          <CompanyData instrumentId={inst.id} isFund={fund !== undefined} />
        )}
      </div>
    </Card>
  );
}

function Loading({ children }: { children?: ReactNode }) {
  return (
    <div aria-busy="true" className="flex flex-col gap-2">
      {children}
      <Skeleton w="100%" h={16} />
      <Skeleton w="90%" h={16} />
      <Skeleton w="60%" h={16} />
    </div>
  );
}

/** No AI: ClearStreet's description of the company, when it has one. */
function CompanyData({ instrumentId, isFund }: { instrumentId: string; isFund: boolean }) {
  const q = useFundamentals(instrumentId);
  if (q.isPending) return <Loading />;
  const description = q.data?.description?.trim();
  if (description) {
    return (
      <>
        <p className="max-w-[72ch] text-[14px] leading-6 text-text-2">{description}</p>
        <p className="text-[12px] text-muted">{COACH_COPY.companyData}</p>
      </>
    );
  }
  if (q.isError) {
    return (
      <div className="flex flex-col items-start gap-2">
        <p role="alert" className="text-[13px] text-loss-text">
          {toAppError(q.error).message}
        </p>
        <Button size="sm" onClick={() => void q.refetch()}>
          {COACH_COPY.tryAgain}
        </Button>
      </div>
    );
  }
  // A fund already has its "What it is" line.
  return isFund ? null : <p className="text-[13px] text-muted">{COACH_COPY.noDescription}</p>;
}

/** The local calendar day of a timestamp. */
function preparedOn(answer: CoachAnswer): string {
  const d = new Date(answer.asOf);
  if (Number.isNaN(d.getTime())) return answer.asOf;
  const pad = (n: number) => String(n).padStart(2, "0");
  return fmtCalendarDate(`${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`);
}

/** An account, money or mode change stops a summary that is being written. */
function problem(error: unknown): string {
  const e = toAppError(error);
  return e.kind === "cancelled_by_user" ? COACH_COPY.companyStopped : e.message;
}

function Summary({ instrumentId, isFund }: { instrumentId: string; isFund: boolean }) {
  const { query, refresh, refreshing } = useCompanySummary(instrumentId, true);
  const answer = query.data;
  if (!answer) {
    if (query.isFetching || query.isPending) {
      return (
        <Loading>
          <p className="text-[13px] text-muted">{COACH_COPY.companyLoading}</p>
        </Loading>
      );
    }
    return (
      <>
        <div className="flex flex-col items-start gap-2">
          <p role="alert" className="text-[13px] text-loss-text">
            {problem(query.error)}
          </p>
          <Button size="sm" onClick={() => void query.refetch()}>
            {COACH_COPY.tryAgain}
          </Button>
        </div>
        <CompanyData instrumentId={instrumentId} isFund={isFund} />
      </>
    );
  }
  return (
    <>
      <RichText
        className="max-w-[72ch]"
        text={answer.text}
        figures={answer.figures}
        citations={answer.citations}
        unverified={answer.unverified}
      />
      <AnsweredBy answer={answer} />
      <div className="flex flex-wrap items-center gap-1.5 text-[12px] text-muted">
        <span>{COACH_COPY.prepared(preparedOn(answer))} ·</span>
        <button
          type="button"
          disabled={refreshing}
          title={COACH_COPY.refreshHint}
          aria-describedby="company-refresh-hint"
          onClick={() => refresh.mutate()}
          className="font-medium text-accent-text hover:underline disabled:opacity-60"
        >
          {refreshing ? COACH_COPY.refreshing : COACH_COPY.refresh}
        </button>
        <span id="company-refresh-hint" className="sr-only">
          {COACH_COPY.refreshHint}
        </span>
      </div>
      {refresh.isError && !refreshing && (
        <p role="alert" className="text-[13px] text-loss-text">
          {problem(refresh.error)}
        </p>
      )}
      <p className="text-[12px] text-muted">
        {COACH_COPY.disclaimer} {COACH_COPY.notARecommendation}
      </p>
    </>
  );
}
