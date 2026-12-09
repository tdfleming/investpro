import { EmptyState, ErrorState } from "../../components";
import { toAppError, type EarningsTranscript } from "../../lib/types";
import { LoadMore, PanelSkeleton } from "./PanelStates";
import { useTranscripts } from "./queries";

export function transcriptTitle(t: EarningsTranscript): string {
  const period = t.period === "OTHER" ? "" : `${t.period} `;
  return `${period}${t.year} earnings call`;
}

/**
 * Earnings call transcripts (UI_SPEC §5.6), newest first, one per page. The newest is open;
 * older ones are collapsed `<details>`. Text is shown as plain text in a scroll box.
 */
export function TranscriptsPanel({ instrumentId }: { instrumentId: string }) {
  const q = useTranscripts(instrumentId);
  if (q.isPending) return <PanelSkeleton label="Loading transcripts" rows={6} />;
  if (q.isError && !q.data) {
    return <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
  }
  const items = q.data.pages.flatMap((p) => p.items);
  if (items.length === 0) {
    return <EmptyState text="No earnings call transcripts for this instrument." />;
  }
  return (
    <div className="flex flex-col gap-3">
      {items.map((t, i) => (
        <details
          key={`${t.year}-${t.period}-${t.date}`}
          open={i === 0}
          className="rounded-md border border-line bg-s1"
        >
          <summary className="cursor-pointer px-4 py-3 text-[14px] font-semibold text-text">
            {transcriptTitle(t)}{" "}
            <span className="font-num text-[12px] font-normal text-muted tabular-nums">
              {t.date}
            </span>
          </summary>
          <div
            tabIndex={0}
            aria-label={`${transcriptTitle(t)} transcript`}
            className="max-h-[480px] overflow-y-auto border-t border-line-soft px-4 py-3 text-[14px] leading-relaxed whitespace-pre-wrap text-text-2"
          >
            {t.content}
          </div>
        </details>
      ))}
      {q.isFetchNextPageError && (
        <ErrorState error={toAppError(q.error)} onRetry={() => void q.fetchNextPage()} />
      )}
      {q.hasNextPage && !q.isFetchNextPageError && (
        <LoadMore
          label="Load older transcript"
          loading={q.isFetchingNextPage}
          onClick={() => void q.fetchNextPage()}
        />
      )}
    </div>
  );
}
