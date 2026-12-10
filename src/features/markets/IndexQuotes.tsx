// Index/ETF quote tiles (UI_SPEC §5.11 panel 3): a fixed list, live via the quote poller.
// The symbols are resolved to instrument UUIDs first (the snapshot cache is keyed by UUID);
// the subscription is replaced when they resolve and removed when the page unmounts.
import { useQueries } from "@tanstack/react-query";
import { Link } from "react-router-dom";
import { Card, Change, ErrorState, LastUpdated, Price, Skeleton } from "../../components";
import { getInstrument } from "../../lib/ipc";
import { toAppError, type Instrument } from "../../lib/types";
import { useQuotes, type Quote } from "../../lib/useQuotes";
import { instrumentPath } from "../market/instrument";
import { instrumentKey } from "../market/InstrumentPage";
import { intervalFor } from "../shell/pollerStatus";

/** The fixed tile list (TASKS.md P8-01). */
export const INDEX_SYMBOLS = ["SPY", "QQQ", "DIA", "IWM"] as const;

/** Quote subscription owner for this panel (IPC.md `set_quote_subscriptions`). */
export const MARKETS_QUOTES_OWNER = "markets";

const DASH = "—";

function QuoteTile({
  symbol,
  instrument,
  quote,
  unavailable,
}: {
  symbol: string;
  instrument: Instrument | undefined;
  quote: Quote | undefined;
  /** The symbol couldn't be looked up: no quote will come. */
  unavailable: boolean;
}) {
  const snapshot = quote?.snapshot;
  const last = snapshot?.last_trade?.price;
  const s = snapshot?.session;
  const loading = !snapshot && !unavailable;
  const body = (
    <>
      <div className="flex items-baseline justify-between gap-2">
        <span className="font-num text-[13px] font-semibold text-text tabular-nums">{symbol}</span>
        <span className="truncate text-[12px] text-muted">{instrument?.name ?? ""}</span>
      </div>
      {snapshot ? (
        <>
          <div className="font-num text-[22px] leading-7 font-semibold text-text tabular-nums">
            {last ? <Price value={last} /> : DASH}
          </div>
          <div className="text-[13px]">
            {s?.change ? (
              <Change
                value={s.change}
                pct={s.change_percent ?? undefined}
                format="price"
                pctFormat="percent"
              />
            ) : (
              <span className="font-num text-muted">{DASH}</span>
            )}
          </div>
        </>
      ) : unavailable ? (
        <p className="text-[13px] text-muted">Quote unavailable.</p>
      ) : (
        <div aria-hidden="true" className="flex flex-col gap-2">
          <Skeleton w={110} h={28} />
          <Skeleton w={140} h={16} />
        </div>
      )}
    </>
  );
  const cls = "flex min-w-[180px] flex-1 flex-col gap-2 rounded-md border border-line bg-bg p-4";
  return (
    <li className="flex min-w-[180px] flex-1" aria-busy={loading ? true : undefined}>
      {instrument ? (
        <Link
          to={instrumentPath(instrument.id)}
          aria-label={`${symbol}: open the instrument page`}
          className={`${cls} hover:bg-s2`}
        >
          {body}
        </Link>
      ) : (
        <div className={cls}>{body}</div>
      )}
    </li>
  );
}

export function IndexQuotes({ marketOpen }: { marketOpen: boolean | null }) {
  const lookups = useQueries({
    queries: INDEX_SYMBOLS.map((symbol) => ({
      queryKey: instrumentKey(symbol),
      queryFn: () => getInstrument(symbol),
      staleTime: Infinity,
    })),
  });
  const instruments = lookups.map((q) => q.data);
  const ids = instruments.flatMap((i) => (i ? [i.id] : []));
  const quotes = useQuotes(MARKETS_QUOTES_OWNER, ids);
  const quoteFor = (id: string | undefined) =>
    id ? quotes.find((q) => q.instrumentId === id) : undefined;

  const failed = lookups.find((q) => q.isError);
  // ISO times sort as text; the newest is last.
  const times = quotes
    .map((q) => q.updatedAt)
    .filter((t): t is string => !!t)
    .sort();
  const latest = times[times.length - 1];

  return (
    <Card
      title="Index ETFs"
      actions={
        latest ? (
          <LastUpdated at={latest} intervalMs={intervalFor("quotes", marketOpen)} label="Quotes" />
        ) : undefined
      }
    >
      <div className="flex flex-col gap-3">
        {failed && (
          <ErrorState
            error={toAppError(failed.error)}
            onRetry={() => lookups.filter((q) => q.isError).forEach((q) => void q.refetch())}
          />
        )}
        <ul aria-label="Index ETF quotes" className="flex flex-wrap gap-3">
          {INDEX_SYMBOLS.map((symbol, i) => (
            <QuoteTile
              key={symbol}
              symbol={symbol}
              instrument={instruments[i]}
              quote={quoteFor(instruments[i]?.id)}
              unavailable={lookups[i]?.isError ?? false}
            />
          ))}
        </ul>
      </div>
    </Card>
  );
}
