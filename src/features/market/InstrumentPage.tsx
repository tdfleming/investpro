import { useCallback, useEffect } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate, useParams } from "react-router-dom";
import { Badge, Button, Card, ErrorState, Skeleton } from "../../components";
import { exchangeName } from "../../lib/exchanges";
import { getBorrowRate, getInstrument } from "../../lib/ipc";
import { hasModifier, isTypingTarget, modalOpen } from "../../lib/keyboard";
import { toAppError, type Instrument, type Side } from "../../lib/types";
import { useTicketStore } from "../orders/useTicketStore";
import { useMode } from "../shell/modeStore";
import { guidedUnavailable } from "../trade/availability";
import { InstrumentTabs } from "../research/InstrumentTabs";
import { researchPath } from "../research/paths";
import { AddToWatchlist } from "../watchlists/AddToWatchlist";
import { AnalystTarget } from "./guided/AnalystTarget";
import { PlainEnglishCard } from "./guided/PlainEnglishCard";
import { PlanFitCard } from "./guided/PlanFitCard";
import { borrowLine, instrumentBadges, showsBorrowLine } from "./instrument";
import { OpenChartButton } from "./OpenChartButton";
import { QuoteBlock } from "./QuoteBlock";

export const instrumentKey = (id: string) => ["instrument", id] as const;
export const borrowRateKey = (id: string) => ["borrow-rate", id] as const;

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
          <Card title="Quote" data-testid="quote-block">
            {/* Subscribe by the instrument's UUID: the URL id may be a ticker or OSI
                symbol, but snapshots are keyed by instrument_id. */}
            <QuoteBlock instrumentId={instrument.data.id} />
          </Card>
          <GuidedCards inst={instrument.data} />
          <Actions inst={instrument.data} />
          <InstrumentTabs instrumentId={instrument.data.id} />
        </>
      )}
    </section>
  );
}

/** Guided mode, for what it can trade: the plain-English and plan-fit cards (UI_SPEC §10.5). */
function GuidedCards({ inst }: { inst: Instrument }) {
  const guided = useMode() === "guided";
  if (!guided || guidedUnavailable(inst) !== null) return null;
  return (
    <>
      <PlainEnglishCard inst={inst} />
      <PlanFitCard instrumentId={inst.id} />
      <AnalystTarget instrumentId={inst.id} />
    </>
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

/**
 * "Easy to borrow · borrow rate 0.25%" under the badges, for shortable stocks only. The
 * rate comes from `get_borrow_rate` (a percent string, never parsed); while it loads, or
 * when there is none or the call fails, the rate part is left out.
 */
function BorrowLine({ inst }: { inst: Instrument }) {
  const shown = showsBorrowLine(inst);
  const rate = useQuery({
    queryKey: borrowRateKey(inst.id),
    queryFn: () => getBorrowRate(inst.id),
    enabled: shown,
    staleTime: 5 * 60_000,
  });
  const text = borrowLine(inst, rate.data);
  if (!text) return null;
  return (
    <p data-testid="borrow-line" className="text-[13px] text-text-2">
      {text}
    </p>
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
        <span className="text-[13px] text-muted" title={inst.venue}>
          <span className="sr-only">Exchange: </span>
          {exchangeName(inst.venue)}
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
      <BorrowLine inst={inst} />
    </header>
  );
}

/** UI_SPEC §5.5 buttons. Ones whose feature hasn't landed yet are disabled with a hint. */
function Actions({ inst }: { inst: Instrument }) {
  const navigate = useNavigate();
  const isOption = inst.instrument_type === "OPTION";
  const openTicket = useTicketStore((s) => s.openTicket);
  const guided = useMode() === "guided";
  // N-4 / N-1 (SAFETY.md §9.2): in Guided mode options (and OSI-shaped symbols), OTC
  // stocks and anything that isn't a stock or fund are view-only: no Buy / Sell, and
  // B / S do nothing. Rust refuses them anyway; this keeps the page honest.
  const viewOnly = guided ? guidedUnavailable(inst) : null;
  // Pro: opens the order ticket pre-filled (UI_SPEC §5.5). Guided: no Pro ticket; Buy /
  // Sell start the Guided trade stepper (UI_SPEC §10.6) for this instrument, so no draft
  // ever lands in the ticket store from Guided mode. Nothing is sent from here either way.
  const trade = useCallback(
    (side: Side) => {
      if (viewOnly !== null) return;
      if (guided) {
        navigate(`/trade/${encodeURIComponent(inst.id)}?side=${side === "BUY" ? "buy" : "sell"}`);
        return;
      }
      openTicket({ symbol: inst.symbol, instrumentId: inst.id, instrument: inst, side });
      navigate("/orders");
    },
    [guided, viewOnly, inst, navigate, openTicket],
  );
  // UI_SPEC §8: B / S do the same as the buttons, only when focus is not in an input.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.defaultPrevented || e.repeat || hasModifier(e)) return;
      if (isTypingTarget(e.target) || modalOpen()) return;
      const key = e.key.toLowerCase();
      if (key !== "b" && key !== "s") return;
      e.preventDefault();
      trade(key === "b" ? "BUY" : "SELL");
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [trade]);
  return (
    <div className="flex flex-wrap gap-2">
      {viewOnly === null ? (
        <>
          <Button aria-keyshortcuts="B" onClick={() => trade("BUY")}>
            Buy
          </Button>
          <Button aria-keyshortcuts="S" onClick={() => trade("SELL")}>
            Sell
          </Button>
        </>
      ) : (
        <p data-testid="guided-view-only" className="self-center text-[13px] text-muted">
          {viewOnly}
        </p>
      )}
      <AddToWatchlist instrumentId={inst.id} />
      <OpenChartButton inst={inst} />
      {/* Pro only (UI_SPEC §10.5): in Guided mode the research feeds the coach card. */}
      {!guided && !isOption && (
        <Button onClick={() => navigate(`/options/${encodeURIComponent(inst.id)}`)}>
          Option chain
        </Button>
      )}
      {!guided && <Button onClick={() => navigate(researchPath(inst.id))}>Research</Button>}
    </div>
  );
}
