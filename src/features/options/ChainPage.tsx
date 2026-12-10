// Option chain (UI_SPEC §5.6, TASKS.md P2-05): expiry tabs, strikes down the middle, calls
// left / puts right, columns BID, ASK, LAST, IV, DELTA, OI. ITM cells get `--s2`.
//
// Data: `get_option_expiries` → `get_option_chain` (contracts + a first snapshot each), then
// live prices from the quote poller via `useQuotes` (one owner for the whole view, covering
// only the underlying and the rows on or near the screen).
//
// Read-only. Clicking a price opens the order ticket (/orders) pre-filled; nothing in this
// file can place an order. Held long contracts get an "Instruction…" button (UI_SPEC §5.7)
// that opens the instruction dialog; only Rust can send an instruction, after its own
// native confirm.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { skipToken, useQuery } from "@tanstack/react-query";
import { useNavigate, useParams } from "react-router-dom";
import { Button, EmptyState, ErrorState, Price, Segmented, Skeleton } from "../../components";
import { cx } from "../../components/cx";
import { compareDecimal } from "../../lib/decimal";
import { fmtFixed, fmtPrice, fmtQty } from "../../lib/format";
import { positionsKey } from "../../lib/events";
import { getOptionChain, getOptionExpiries, getPositions } from "../../lib/ipc";
import {
  toAppError,
  type MarketDataSnapshot,
  type OptionsContract,
  type Position,
} from "../../lib/types";
import { useQuotes } from "../../lib/useQuotes";
import { useSelectedAccountId } from "../orders/useOrderData";
import { useTicketStore } from "../orders/useTicketStore";
import { InstructionButton, useInstructionDialog } from "./InstructionButton";
import { isInstructable } from "./instructionSchema";

export const NO_EXPIRIES_TEXT = "No option contracts are listed for this instrument.";
export const NO_CONTRACTS_TEXT = "No contracts for this expiry.";
/** The API returns `greeks.iv` as a placeholder `0` and says not to use it (spec SnapshotGreeks). */
export const IV_WITHHELD_TEXT = "ClearStreet does not provide implied volatility yet.";

const DASH = "—";
const MONTHS: Record<string, string> = {
  "01": "Jan",
  "02": "Feb",
  "03": "Mar",
  "04": "Apr",
  "05": "May",
  "06": "Jun",
  "07": "Jul",
  "08": "Aug",
  "09": "Sep",
  "10": "Oct",
  "11": "Nov",
  "12": "Dec",
};

/** "2027-01-15" → "Jan 15, 2027" (string parsing only; no Date, so no timezone shift). */
export function fmtExpiry(date: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  const month = m ? MONTHS[m[2]] : undefined;
  if (!m || !month) return date;
  return `${month} ${m[3].replace(/^0/, "")}, ${m[1]}`;
}

export type ChainRow = { strike: string; call?: OptionsContract; put?: OptionsContract };

/** Groups contracts into one row per strike (exact decimal comparison), ascending. */
export function buildRows(contracts: readonly OptionsContract[]): ChainRow[] {
  const sorted = [...contracts].sort((a, b) => compareDecimal(a.strike_price, b.strike_price) ?? 0);
  const rows: ChainRow[] = [];
  for (const c of sorted) {
    let row = rows[rows.length - 1];
    if (!row || compareDecimal(row.strike, c.strike_price) !== 0) {
      row = { strike: c.strike_price };
      rows.push(row);
    }
    if (c.contract_type === "CALL" && !row.call) row.call = c;
    else if (c.contract_type === "PUT" && !row.put) row.put = c;
  }
  return rows;
}

/**
 * In the money: a call whose strike is below the underlying's last price, or a put whose
 * strike is above it. Exact decimal comparison; unknown last price → false.
 */
export function isItm(
  type: OptionsContract["contract_type"],
  strike: string,
  underlyingLast: string | null | undefined,
): boolean {
  if (!underlyingLast) return false;
  const cmp = compareDecimal(strike, underlyingLast);
  if (type === "CALL") return cmp === -1;
  if (type === "PUT") return cmp === 1;
  return false;
}

/** Visibility changes settle this long before the quote subscription is replaced. */
export const VISIBLE_ROWS_DEBOUNCE_MS = 250;
/** Rows this close to the viewport count as visible, so a short scroll shows live prices. */
export const VISIBLE_ROWS_MARGIN = "200px 0px";

/**
 * Which chain rows (by strike) are on or near the screen, from an IntersectionObserver.
 * Returns a ref callback for each `<tr data-strike>` and the visible strikes, or `null`
 * when IntersectionObserver isn't available (then every row counts as visible).
 * Updates are debounced so fast scrolling doesn't churn the quote poller.
 */
function useVisibleStrikes(): {
  observeRow: (el: HTMLTableRowElement | null) => (() => void) | undefined;
  visible: ReadonlySet<string> | null;
} {
  const supported = typeof IntersectionObserver !== "undefined";
  const [visible, setVisible] = useState<ReadonlySet<string> | null>(() =>
    supported ? new Set() : null,
  );
  const observer = useRef<IntersectionObserver | null>(null);
  const rows = useRef(new Set<HTMLTableRowElement>());
  const current = useRef(new Set<string>());
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const schedule = useCallback(() => {
    clearTimeout(timer.current);
    timer.current = setTimeout(
      () => setVisible(new Set(current.current)),
      VISIBLE_ROWS_DEBOUNCE_MS,
    );
  }, []);

  useEffect(() => {
    if (!supported) return;
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const strike = (e.target as HTMLElement).dataset.strike;
          if (strike === undefined) continue;
          if (e.isIntersecting) current.current.add(strike);
          else current.current.delete(strike);
        }
        schedule();
      },
      { rootMargin: VISIBLE_ROWS_MARGIN },
    );
    observer.current = io;
    for (const el of rows.current) io.observe(el);
    return () => {
      io.disconnect();
      observer.current = null;
      clearTimeout(timer.current);
    };
  }, [supported, schedule]);

  const observeRow = useCallback(
    (el: HTMLTableRowElement | null) => {
      if (!el) return undefined;
      const strike = el.dataset.strike;
      rows.current.add(el);
      observer.current?.observe(el);
      return () => {
        rows.current.delete(el);
        observer.current?.unobserve(el);
        if (strike !== undefined && current.current.delete(strike)) schedule();
      };
    },
    [schedule],
  );

  return { observeRow, visible };
}

/**
 * Instruments the chain subscribes to: the underlying plus the contracts of the visible
 * rows (`visible === null` means all rows), in row order.
 */
export function chainSubscriptionIds(
  underlyingId: string,
  rows: readonly ChainRow[],
  visible: ReadonlySet<string> | null,
): string[] {
  if (!underlyingId) return [];
  const ids = [underlyingId];
  for (const row of rows) {
    if (visible !== null && !visible.has(row.strike)) continue;
    if (row.call) ids.push(row.call.id);
    if (row.put) ids.push(row.put.id);
  }
  return ids;
}

export type PriceField = "bid" | "ask" | "last";

/** What a price click carries to the order ticket. */
export type TicketRequest = {
  contract: OptionsContract;
  /** Hitting the bid sells; lifting the ask (or the last price) buys. */
  side: "BUY" | "SELL";
  field: PriceField;
  price: string;
};

const SIDE_FOR: Record<PriceField, TicketRequest["side"]> = {
  bid: "SELL",
  ask: "BUY",
  last: "BUY",
};

function priceOf(snapshot: MarketDataSnapshot | undefined, field: PriceField): string | null {
  if (!snapshot) return null;
  if (field === "bid") return snapshot.last_quote?.bid ?? null;
  if (field === "ask") return snapshot.last_quote?.ask ?? null;
  return snapshot.last_trade?.price ?? null;
}

function Osi({ symbol }: { symbol: string }) {
  // Exact OSI symbol: monospace, spaces preserved (CLAUDE.md rule 6). Never trimmed.
  return (
    <span
      data-testid="osi"
      className="font-num text-[12px] text-text-2"
      style={{ whiteSpace: "pre" }}
    >
      {symbol}
    </span>
  );
}

type SideCellsProps = {
  contract: OptionsContract | undefined;
  snapshot: MarketDataSnapshot | undefined;
  itm: boolean;
  /** Calls show the OSI column on the far left, puts on the far right. */
  osiFirst: boolean;
  onPick: (req: TicketRequest) => void;
  /** The held long position in this contract, if any (shows "Instruction…"). */
  held?: Position;
  onInstruct: (position: Position) => void;
};

function SideCells({
  contract,
  snapshot,
  itm,
  osiFirst,
  onPick,
  held,
  onInstruct,
}: SideCellsProps) {
  const td = cx("px-3 whitespace-nowrap text-right font-num tabular-nums", itm && "bg-s2");
  const itmAttr = itm ? "true" : undefined;

  function priceCell(field: PriceField) {
    const price = priceOf(snapshot, field);
    if (!contract || !price) {
      return (
        <td key={field} className={td} data-itm={itmAttr}>
          {DASH}
        </td>
      );
    }
    const side = SIDE_FOR[field];
    return (
      <td key={field} className={td} data-itm={itmAttr}>
        <button
          type="button"
          aria-label={`${side === "BUY" ? "Buy" : "Sell"} ${contract.symbol} at ${field} ${fmtPrice(price)}`}
          onClick={() => onPick({ contract, side, field, price })}
          className="rounded-[4px] px-1 text-text hover:bg-s3 hover:text-accent-text"
        >
          <Price value={price} />
        </button>
      </td>
    );
  }

  const delta = snapshot?.greeks?.delta;
  const oi = snapshot?.open_interest ?? contract?.open_interest;
  const cells = [
    priceCell("bid"),
    priceCell("ask"),
    priceCell("last"),
    <td key="iv" className={td} data-itm={itmAttr} title={IV_WITHHELD_TEXT}>
      {DASH}
    </td>,
    <td key="delta" className={td} data-itm={itmAttr}>
      {delta ? fmtFixed(delta, 2) : DASH}
    </td>,
    <td key="oi" className={td} data-itm={itmAttr}>
      {oi === null || oi === undefined ? DASH : fmtQty(String(oi))}
    </td>,
  ];
  const osi = (
    <td key="osi" className={cx("px-3 text-left", itm && "bg-s2")} data-itm={itmAttr}>
      {contract ? (
        <span className="flex items-center gap-2">
          <Osi symbol={contract.symbol} />
          {held && <InstructionButton position={held} onOpen={onInstruct} />}
        </span>
      ) : (
        DASH
      )}
    </td>
  );
  return <>{osiFirst ? [osi, ...cells] : [...cells, osi]}</>;
}

const SIDE_HEADERS = ["Bid", "Ask", "Last", "IV", "Delta", "OI"] as const;

function headerCell(label: string, key: string, align: "left" | "right" | "center" = "right") {
  return (
    <th
      key={key}
      scope="col"
      title={label === "IV" ? IV_WITHHELD_TEXT : undefined}
      className={cx(
        "sticky top-8 z-10 h-8 border-b border-line bg-s1 px-3 text-[11px] font-semibold tracking-[0.06em] whitespace-nowrap text-muted uppercase",
        align === "right" ? "text-right" : align === "left" ? "text-left" : "text-center",
      )}
    >
      {label}
    </th>
  );
}

type ChainTableProps = {
  expiry: string;
  rows: ChainRow[];
  snapshotFor: (id: string) => MarketDataSnapshot | undefined;
  underlyingLast: string | null;
  onPick: (req: TicketRequest) => void;
  /** Ref callback that tracks whether a row is on screen (quote subscriptions). */
  observeRow: (el: HTMLTableRowElement | null) => (() => void) | undefined;
  heldFor: (contractId: string) => Position | undefined;
  onInstruct: (position: Position) => void;
};

function ChainTable({
  expiry,
  rows,
  snapshotFor,
  underlyingLast,
  onPick,
  observeRow,
  heldFor,
  onInstruct,
}: ChainTableProps) {
  const group =
    "sticky top-0 z-10 h-8 bg-s1 px-3 text-[12px] font-semibold tracking-[0.06em] text-text-2 uppercase";
  return (
    <div className="w-full overflow-x-auto">
      <table className="w-full border-collapse text-[13px]">
        <caption className="sr-only">{`Option chain, ${fmtExpiry(expiry)}`}</caption>
        <thead>
          <tr>
            <th scope="colgroup" colSpan={7} className={cx(group, "text-left")}>
              Calls
            </th>
            <th scope="col" className={group}>
              <span className="sr-only">Strike</span>
            </th>
            <th scope="colgroup" colSpan={7} className={cx(group, "text-right")}>
              Puts
            </th>
          </tr>
          <tr>
            {headerCell("Contract", "c-osi", "left")}
            {SIDE_HEADERS.map((h) => headerCell(h, `c-${h}`))}
            {headerCell("Strike", "strike", "center")}
            {SIDE_HEADERS.map((h) => headerCell(h, `p-${h}`))}
            {headerCell("Contract", "p-osi", "left")}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr
              key={row.strike}
              ref={observeRow}
              data-strike={row.strike}
              data-testid="chain-row"
              className="h-9 border-b border-line-soft odd:bg-s1 even:bg-row-alt"
            >
              <SideCells
                contract={row.call}
                snapshot={row.call ? snapshotFor(row.call.id) : undefined}
                itm={isItm("CALL", row.strike, underlyingLast)}
                osiFirst
                onPick={onPick}
                held={row.call ? heldFor(row.call.id) : undefined}
                onInstruct={onInstruct}
              />
              <th
                scope="row"
                className="border-x border-line bg-s3 px-3 text-center font-num font-semibold tabular-nums text-text"
              >
                {fmtPrice(row.strike)}
              </th>
              <SideCells
                contract={row.put}
                snapshot={row.put ? snapshotFor(row.put.id) : undefined}
                itm={isItm("PUT", row.strike, underlyingLast)}
                osiFirst={false}
                onPick={onPick}
                held={row.put ? heldFor(row.put.id) : undefined}
                onInstruct={onInstruct}
              />
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function SkeletonRows() {
  return (
    <div aria-busy="true" aria-label="Loading option chain" className="flex flex-col gap-2">
      {Array.from({ length: 8 }, (_, i) => (
        <Skeleton key={i} w="100%" h={28} />
      ))}
    </div>
  );
}

export function ChainPage() {
  const { underlyingId = "" } = useParams();
  const navigate = useNavigate();
  const [picked, setPicked] = useState<string | null>(null);
  const openTicket = useTicketStore((st) => st.openTicket);
  // Opens the real ticket pre-filled with the contract, side and price (exact OSI symbol).
  const pickPrice = (request: TicketRequest) => {
    openTicket({
      symbol: request.contract.symbol,
      instrumentId: request.contract.id,
      side: request.side,
      limitPrice: request.price,
    });
    navigate("/orders");
  };

  // Held long contracts of the selected account (read-only; kept fresh by position-update).
  const accountId = useSelectedAccountId();
  const positionsQ = useQuery({
    queryKey: positionsKey(accountId),
    queryFn: getPositions,
    enabled: accountId !== undefined,
  });
  const heldFor = useMemo(() => {
    const held = new Map<string, Position>();
    for (const p of positionsQ.data ?? []) if (isInstructable(p)) held.set(p.instrument_id, p);
    return (id: string) => held.get(id);
  }, [positionsQ.data]);
  const instruction = useInstructionDialog();

  const expiriesQ = useQuery({
    queryKey: ["optionExpiries", underlyingId],
    queryFn: underlyingId ? () => getOptionExpiries(underlyingId) : skipToken,
  });
  const expiries = useMemo(() => expiriesQ.data ?? [], [expiriesQ.data]);
  const expiry = picked !== null && expiries.includes(picked) ? picked : (expiries[0] ?? null);

  const chainQ = useQuery({
    queryKey: ["optionChain", underlyingId, expiry],
    queryFn: expiry ? () => getOptionChain(underlyingId, expiry) : skipToken,
  });
  const contracts = useMemo(() => chainQ.data?.contracts ?? [], [chainQ.data]);
  const rows = useMemo(() => buildRows(contracts), [contracts]);

  // One owner for the whole view: the underlying plus the contracts of the rows on (or
  // near) the screen. Off-screen rows drop out of the subscription after a short debounce.
  const { observeRow, visible } = useVisibleStrikes();
  const ids = useMemo(
    () => chainSubscriptionIds(underlyingId, rows, visible),
    [underlyingId, rows, visible],
  );
  const quotes = useQuotes(`options:${underlyingId}`, ids);

  const snapshotFor = useMemo(() => {
    const live = new Map<string, MarketDataSnapshot>();
    for (const q of quotes) if (q.snapshot) live.set(q.instrumentId, q.snapshot);
    const initial = new Map<string, MarketDataSnapshot>();
    for (const s of chainQ.data?.snapshots ?? []) initial.set(s.instrument_id, s);
    // Live poller data wins; the chain's own snapshot fills in until the first poll.
    return (id: string) => live.get(id) ?? initial.get(id);
  }, [quotes, chainQ.data]);

  const underlying = snapshotFor(underlyingId);
  const underlyingLast = underlying?.last_trade?.price ?? null;
  const title = underlying ? `${underlying.symbol} options` : "Options chain";

  let body;
  if (expiriesQ.isPending && underlyingId) {
    body = <SkeletonRows />;
  } else if (expiriesQ.isError) {
    body = (
      <ErrorState error={toAppError(expiriesQ.error)} onRetry={() => void expiriesQ.refetch()} />
    );
  } else if (expiries.length === 0 || expiry === null) {
    body = (
      <EmptyState
        text={NO_EXPIRIES_TEXT}
        action={
          <Button size="sm" onClick={() => navigate(`/instrument/${underlyingId}`)}>
            Back to instrument
          </Button>
        }
      />
    );
  } else {
    let table;
    if (chainQ.isPending) {
      table = <SkeletonRows />;
    } else if (chainQ.isError) {
      table = <ErrorState error={toAppError(chainQ.error)} onRetry={() => void chainQ.refetch()} />;
    } else if (rows.length === 0) {
      table = (
        <EmptyState
          text={NO_CONTRACTS_TEXT}
          action={
            <Button size="sm" onClick={() => void chainQ.refetch()}>
              Reload
            </Button>
          }
        />
      );
    } else {
      table = (
        <ChainTable
          expiry={expiry}
          rows={rows}
          snapshotFor={snapshotFor}
          underlyingLast={underlyingLast}
          onPick={pickPrice}
          observeRow={observeRow}
          heldFor={heldFor}
          onInstruct={instruction.open}
        />
      );
    }
    body = (
      <>
        {/* UI_SPEC §5.6 (N1-01): a 40 px form control that never clips its dates; the
            wrapper keeps its height and leaves room for a classic scrollbar below. */}
        <div
          data-testid="expiry-picker"
          className="flex-none overflow-x-auto pb-2 [scrollbar-gutter:stable]"
        >
          <Segmented
            ariaLabel="Expiry"
            size="md"
            value={expiry}
            onChange={setPicked}
            options={expiries.map((d) => ({
              value: d,
              label: <span className="whitespace-nowrap">{fmtExpiry(d)}</span>,
            }))}
          />
        </div>
        {table}
      </>
    );
  }

  return (
    <section className="flex flex-col gap-4">
      <header className="flex items-baseline gap-4">
        <h1 className="text-[22px] font-bold text-text">{title}</h1>
        {underlyingLast ? (
          <span className="text-[14px] text-text-2">
            Last <Price value={underlyingLast} className="text-text" />
          </span>
        ) : null}
      </header>
      {body}
      {instruction.dialog}
    </section>
  );
}
