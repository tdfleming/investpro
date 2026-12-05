import { useQuery } from "@tanstack/react-query";
import { useNavigate, useParams } from "react-router-dom";
import { Badge, Button, Card, EmptyState, ErrorState, Skeleton } from "../../components";
import { getInstrument } from "../../lib/ipc";
import { toAppError, type Instrument } from "../../lib/types";
import { instrumentBadges } from "./instrument";

export const instrumentKey = (id: string) => ["instrument", id] as const;

/** Shown in the quote block until the quote poller lands (task P2-03). */
export const QUOTE_PENDING_TEXT = "Live quotes aren't connected yet.";

/**
 * Instrument page (`/instrument/:id`, UI_SPEC §5.5): header (symbol, name, exchange,
 * badges), quote block and actions. The id may be a UUID, ticker or OSI symbol and is
 * passed to `get_instrument` exactly as it appears in the URL (decoded, never trimmed).
 */
export function InstrumentPage() {
  const { id = "" } = useParams<{ id: string }>();
  const instrument = useQuery({
    queryKey: instrumentKey(id),
    queryFn: () => getInstrument(id),
    enabled: id !== "",
  });

  return (
    <section aria-labelledby="instrument-title" className="flex flex-col gap-6">
      {instrument.isPending ? (
        <HeaderSkeleton />
      ) : instrument.isError ? (
        <>
          <h1 id="instrument-title" className="sr-only">
            Instrument
          </h1>
          <ErrorState
            error={toAppError(instrument.error)}
            onRetry={() => void instrument.refetch()}
          />
        </>
      ) : (
        <>
          <InstrumentHeader inst={instrument.data} />
          <QuoteBlock />
          <Actions inst={instrument.data} />
        </>
      )}
    </section>
  );
}

function HeaderSkeleton() {
  return (
    <div className="flex flex-col gap-3" aria-busy="true">
      <h1 id="instrument-title" className="sr-only">
        Loading instrument
      </h1>
      <Skeleton w={140} h={28} />
      <Skeleton w={260} h={16} />
      <div className="flex gap-2">
        <Skeleton w={110} h={20} />
        <Skeleton w={90} h={20} />
        <Skeleton w={100} h={20} />
      </div>
    </div>
  );
}

/** UI_SPEC §5.5 header: symbol (mono 22/600), name, exchange, badges. */
export function InstrumentHeader({ inst }: { inst: Instrument }) {
  const badges = instrumentBadges(inst);
  return (
    <header className="flex flex-col gap-2">
      <div className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <h1
          id="instrument-title"
          className="font-num text-[22px] font-semibold whitespace-pre text-text tabular-nums"
        >
          {inst.symbol}
        </h1>
        {inst.name && <span className="text-[14px] text-text-2">{inst.name}</span>}
        <span className="text-[13px] text-muted">
          <span className="sr-only">Exchange: </span>
          {inst.venue}
        </span>
      </div>
      {badges.length > 0 && (
        <ul aria-label="Attributes" className="flex flex-wrap gap-2">
          {badges.map((b) => (
            <li key={b.label}>
              <Badge tone={b.tone}>{b.label}</Badge>
            </li>
          ))}
        </ul>
      )}
    </header>
  );
}

/**
 * Quote block placeholder. TODO(P2-03): replace the body with the live quote (last,
 * change and %, bid/ask/size, volume, previous close, "ClearStreet · Ns ago") from
 * `useQuotes("instrument:<id>", [id])`.
 */
function QuoteBlock() {
  return (
    <Card title="Quote" data-testid="quote-block">
      <EmptyState text={QUOTE_PENDING_TEXT} className="py-6" />
    </Card>
  );
}

/** UI_SPEC §5.5 buttons. Ones whose feature hasn't landed yet are disabled with a hint. */
function Actions({ inst }: { inst: Instrument }) {
  const navigate = useNavigate();
  const isOption = inst.instrument_type === "OPTION";
  return (
    <div className="flex flex-wrap gap-2">
      <Button disabled title="Order ticket arrives in Phase 3">
        Buy
      </Button>
      <Button disabled title="Order ticket arrives in Phase 3">
        Sell
      </Button>
      <Button disabled title="Watchlists arrive in a later task">
        Add to watchlist
      </Button>
      <Button disabled title="Chart window arrives in a later task">
        Open chart
      </Button>
      {!isOption && (
        <Button onClick={() => navigate(`/options/${encodeURIComponent(inst.id)}`)}>
          Option chain
        </Button>
      )}
      <Button onClick={() => navigate(`/research/${encodeURIComponent(inst.id)}`)}>Research</Button>
    </div>
  );
}
