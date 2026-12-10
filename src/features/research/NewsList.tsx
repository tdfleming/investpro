import { useState } from "react";
import { Badge, Callout, EmptyState, ErrorState } from "../../components";
import { openNewsLink } from "../../lib/ipc";
import { toAppError, type NewsItem } from "../../lib/types";
import { LoadMore, PanelSkeleton } from "./PanelStates";
import { useNews } from "./queries";
import { fmtDateTime } from "./researchFormat";

/** Accessible name of an article's open button. */
export function openLabel(item: NewsItem): string {
  return `${item.title} (${item.publisher}, opens in your browser)`;
}

/**
 * News list (UI_SPEC §5.5 News tab, §5.6 Research News tab), 20 per page with "Load more".
 * A headline is a real `<button>`: Rust opens the article in the system browser
 * (`open_news_link`, http/https links it returned only). The webview never navigates to it.
 */
export function NewsList({
  instrumentIds,
  emptyText = "No news for this instrument yet.",
}: {
  instrumentIds: readonly string[];
  /** Empty-state sentence (the Markets headlines use their own, UI_SPEC §5.11). */
  emptyText?: string;
}) {
  const q = useNews(instrumentIds);
  const [openError, setOpenError] = useState<string | null>(null);

  if (q.isPending) return <PanelSkeleton label="Loading news" rows={5} />;
  if (q.isError && !q.data) {
    return <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
  }
  const items = q.data.pages.flatMap((p) => p.items);
  if (items.length === 0) return <EmptyState text={emptyText} />;

  const open = (url: string) => {
    setOpenError(null);
    openNewsLink(url).catch((e: unknown) => setOpenError(toAppError(e).message));
  };

  return (
    <div className="flex flex-col gap-3">
      {openError && (
        <Callout tone="loss" role="alert">
          {openError}
        </Callout>
      )}
      <ul aria-label="News" className="flex flex-col divide-y divide-line-soft">
        {items.map((n, i) => (
          <li key={`${n.url ?? n.title}-${i}`} className="flex flex-col gap-1 py-3">
            {n.url !== null ? (
              <button
                type="button"
                onClick={() => {
                  if (n.url !== null) open(n.url);
                }}
                aria-label={openLabel(n)}
                className="self-start rounded-[4px] text-left text-[14px] font-semibold text-text hover:text-accent-text hover:underline"
              >
                {n.title}
                <span aria-hidden="true" className="ml-1 text-muted">
                  ↗
                </span>
              </button>
            ) : (
              <p className="text-[14px] font-semibold text-text">{n.title}</p>
            )}
            <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[12px] text-muted">
              <span>{n.publisher}</span>
              <span aria-hidden="true">·</span>
              <time dateTime={n.published_at} className="font-num tabular-nums">
                {fmtDateTime(n.published_at)}
              </time>
              {n.news_type === "PRESS_RELEASE" && <Badge tone="outline">Press release</Badge>}
              {n.instruments
                .filter((ins) => ins.symbol)
                .slice(0, 6)
                .map((ins) => (
                  <span
                    key={ins.instrument_id}
                    className="font-num whitespace-pre text-text-2 tabular-nums"
                  >
                    {ins.symbol}
                  </span>
                ))}
            </p>
            {n.text && <p className="line-clamp-2 text-[13px] text-text-2">{n.text}</p>}
          </li>
        ))}
      </ul>
      {q.isFetchNextPageError && (
        <ErrorState error={toAppError(q.error)} onRetry={() => void q.fetchNextPage()} />
      )}
      {q.hasNextPage && !q.isFetchNextPageError && (
        <LoadMore
          label="Load more"
          loading={q.isFetchingNextPage}
          onClick={() => void q.fetchNextPage()}
        />
      )}
    </div>
  );
}
