// Instrument page quote block (UI_SPEC §5.5): last, change and %, bid/ask/size, volume,
// previous close, "ClearStreet · Ns ago". Live via the quote poller (TASKS.md P2-03).
import type { ReactNode } from "react";
import { Change, LastUpdated, Price, Skeleton } from "../../components";
import { fmtQty } from "../../lib/format";
import { useQuote } from "../../lib/useQuotes";
import { intervalFor } from "../shell/pollerStatus";

export type QuoteBlockProps = {
  /** Instrument UUID (the snapshot's `instrument_id`). */
  instrumentId: string;
  /** Subscription owner. Default `instrument:<instrumentId>`. */
  owner?: string;
  /** Market open state, for the staleness threshold. Unknown → closed pace (60 s). */
  marketOpen?: boolean | null;
};

const DASH = "—";

/** Integer share counts arrive as JSON numbers; format them like any quantity. */
function size(n: number | null | undefined): string {
  return n === null || n === undefined ? DASH : fmtQty(String(n));
}

function PriceOrDash({ value }: { value: string | null | undefined }) {
  return value ? <Price value={value} /> : <span className="font-num">{DASH}</span>;
}

function Stat({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-0.5">
      <dt className="text-[11px] font-semibold uppercase tracking-[0.06em] text-muted">{label}</dt>
      <dd className="font-num text-[13px] tabular-nums text-text">{children}</dd>
    </div>
  );
}

export function QuoteBlock({ instrumentId, owner, marketOpen = null }: QuoteBlockProps) {
  const { snapshot, updatedAt } = useQuote(owner ?? `instrument:${instrumentId}`, instrumentId);

  if (!snapshot) {
    return (
      <section aria-label="Quote" aria-busy="true" className="flex flex-col gap-2">
        <Skeleton w={140} h={28} />
        <Skeleton w={260} h={16} />
      </section>
    );
  }

  const q = snapshot.last_quote;
  const s = snapshot.session;
  const volume = s.cumulative_volume ?? snapshot.cumulative_volume;

  return (
    <section aria-label="Quote" className="flex flex-col gap-3">
      <div className="flex items-baseline gap-3">
        <span className="text-[22px] font-semibold" data-testid="quote-last">
          <PriceOrDash value={snapshot.last_trade?.price} />
        </span>
        {s.change ? (
          <Change
            value={s.change}
            pct={s.change_percent ?? undefined}
            format="price"
            pctFormat="percent"
          />
        ) : null}
      </div>

      <dl className="flex flex-wrap gap-x-6 gap-y-2">
        <Stat label="Bid">
          <PriceOrDash value={q?.bid} /> × {size(q?.bid_size)}
        </Stat>
        <Stat label="Ask">
          <PriceOrDash value={q?.ask} /> × {size(q?.ask_size)}
        </Stat>
        <Stat label="Volume">{size(volume)}</Stat>
        <Stat label="Prev close">
          <PriceOrDash value={s.previous_close} />
        </Stat>
      </dl>

      {updatedAt ? (
        <LastUpdated
          at={updatedAt}
          intervalMs={intervalFor("quotes", marketOpen)}
          label="ClearStreet"
        />
      ) : null}
    </section>
  );
}
