// Practice (`/practice`, Guided practice only; UI_SPEC §10.7, task N2-03). Everything here
// talks to the paper engine (`paper_*` commands), which never calls a ClearStreet order
// endpoint (SAFETY.md N-9). Reset goes through Rust's native "Reset practice account?"
// dialog; its safe button is `cancelled_by_user`. Money stays a string (CLAUDE.md rule 3).
// The "Graduate to real money" card (N6-03) reads `learn_graduation` and offers the switch.
import { useId, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Card,
  Change,
  DataTable,
  EmptyState,
  ErrorState,
  LastUpdated,
  PracticeBadge,
  Skeleton,
  Tile,
  type DataTableColumn,
} from "../../components";
import { ratioPercent, subtractDecimal } from "../../lib/decimal";
import { paperKeys, planHealthKey } from "../../lib/events";
import { fmtMoney, fmtPrice, fmtQty, fmtTime } from "../../lib/format";
import { paperCancelOrder, paperCreateAccount, paperResetAccount } from "../../lib/ipc";
import { toAppError, type AppError, type PaperFill, type PaperOrder } from "../../lib/types";
import { AmountField } from "./AmountField";
import { GraduationCard } from "./GraduationCard";
import {
  DEFAULT_PRACTICE_AMOUNT,
  paperOrderSummary,
  practiceAmountError,
  PRACTICE_COPY,
} from "./copy";
import {
  PAPER_REFRESH_MS,
  usePaperAccount,
  usePaperAllOrders,
  usePaperFills,
  usePaperOpenOrders,
} from "./queries";

/** Rust's cap on `paper_list_orders` (IPC.md): at the cap the count shows "200+". */
const ORDER_LIST_CAP = 200;

/** "Dec 10, 10:42:17" (local). */
function fmtWhen(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "—";
  const day = d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
  return `${day}, ${fmtTime(iso)}`;
}

/** The startingCash field error from Rust's `validation` details, else null. */
function startingCashError(err: AppError): string | null {
  return err.details?.startingCash ?? null;
}

/** Refetches everything practice: Rust also emits `paper-update`, this covers a missed one. */
function useRefreshPaper() {
  const queryClient = useQueryClient();
  return () => {
    void queryClient.invalidateQueries({ queryKey: paperKeys.all });
    void queryClient.invalidateQueries({ queryKey: planHealthKey });
  };
}

export function PracticePage() {
  const account = usePaperAccount();
  const ready = account.data !== undefined && account.data !== null;

  return (
    <section aria-labelledby="practice-title" className="flex flex-col gap-6">
      <header className="flex flex-col gap-2">
        <div className="flex items-center gap-3">
          <h1 id="practice-title" className="text-[22px] font-bold text-text">
            {PRACTICE_COPY.title}
          </h1>
          <PracticeBadge />
        </div>
        <p className="text-[14px] text-text-2">{PRACTICE_COPY.lead}</p>
      </header>

      {account.data === null ? (
        <CreateCard />
      ) : ready ? (
        <>
          <PracticeTiles />
          <GraduationCard />
          <OpenOrdersCard />
          <FillsCard />
          <ResetCard startingCash={account.data.startingCash} />
          <p className="text-[13px] text-muted">{PRACTICE_COPY.settle}</p>
        </>
      ) : account.isPending ? (
        <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4" data-testid="practice-loading">
          {[0, 1, 2, 3].map((i) => (
            <Skeleton key={i} w="100%" h={96} />
          ))}
        </div>
      ) : account.isError ? (
        <ErrorState error={toAppError(account.error)} onRetry={() => void account.refetch()} />
      ) : null}
    </section>
  );
}

function CreateCard() {
  const id = useId();
  const refresh = useRefreshPaper();
  const [amount, setAmount] = useState(DEFAULT_PRACTICE_AMOUNT);
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  async function create() {
    setError(null);
    const local = practiceAmountError(amount);
    setFieldError(local);
    if (local) return;
    setBusy(true);
    try {
      await paperCreateAccount(amount);
      refresh();
    } catch (e) {
      const err = toAppError(e);
      const field = startingCashError(err);
      if (field) setFieldError(field);
      else setError(err.message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card>
      <div className="flex flex-col gap-4">
        <p className="text-[14px] text-text">{PRACTICE_COPY.create.body}</p>
        <AmountField
          id={`${id}-amount`}
          value={amount}
          onChange={setAmount}
          error={fieldError ?? undefined}
          disabled={busy}
        />
        {error && (
          <p role="alert" className="text-[13px] text-loss-text">
            {error}
          </p>
        )}
        <div>
          <Button variant="primary" disabled={busy} onClick={() => void create()}>
            {PRACTICE_COPY.create.action}
          </Button>
        </div>
      </div>
    </Card>
  );
}

function PracticeTiles() {
  const account = usePaperAccount();
  const orders = usePaperAllOrders();
  const a = account.data;
  const gain = a ? subtractDecimal(a.equity, a.startingCash) : null;
  const gainPct = a && gain !== null ? ratioPercent(gain, a.startingCash) : null;
  const filled = orders.data?.filter((o) => o.status === "filled").length;
  const trades =
    filled === undefined
      ? orders.isError
        ? "—"
        : "…"
      : orders.data && orders.data.length >= ORDER_LIST_CAP
        ? `${filled}+`
        : String(filled);
  const at = account.dataUpdatedAt > 0 ? new Date(account.dataUpdatedAt).toISOString() : null;
  if (!a) return null;
  return (
    <div className="flex flex-col gap-2">
      <div className="grid gap-4 sm:grid-cols-2 xl:grid-cols-4">
        <Tile
          label={PRACTICE_COPY.tiles.value}
          value={fmtMoney(a.equity)}
          sub={PRACTICE_COPY.tiles.startedWith(fmtMoney(a.startingCash))}
        />
        <Tile label={PRACTICE_COPY.tiles.cash} value={fmtMoney(a.cash)} />
        <Tile
          label={PRACTICE_COPY.tiles.gain}
          value={
            gain === null ? (
              "—"
            ) : (
              <Change value={gain} pct={gainPct ?? undefined} pctFormat="percent" />
            )
          }
        />
        <Tile label={PRACTICE_COPY.tiles.trades} value={trades} />
      </div>
      {at && (
        <div className="flex justify-end">
          <LastUpdated at={at} intervalMs={PAPER_REFRESH_MS} label={PRACTICE_COPY.title} />
        </div>
      )}
    </div>
  );
}

function OpenOrdersCard() {
  const orders = usePaperOpenOrders();
  const refresh = useRefreshPaper();
  const [cancelling, setCancelling] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function cancel(o: PaperOrder) {
    setError(null);
    setCancelling(o.id);
    try {
      await paperCancelOrder(o.id);
      refresh();
    } catch (e) {
      setError(toAppError(e).message);
    } finally {
      setCancelling(null);
    }
  }

  const columns: readonly DataTableColumn<PaperOrder>[] = [
    {
      key: "order",
      header: "Order",
      cell: (o) => <span className="text-text">{paperOrderSummary(o)}</span>,
    },
    {
      key: "placed",
      header: "Placed",
      numeric: true,
      cell: (o) => fmtWhen(o.createdAt),
    },
    {
      key: "action",
      header: "Actions",
      headerHidden: true,
      width: "110px",
      cell: (o) => (
        <Button
          size="sm"
          disabled={cancelling !== null}
          aria-label={PRACTICE_COPY.openOrders.cancelLabel(paperOrderSummary(o))}
          onClick={() => void cancel(o)}
        >
          {PRACTICE_COPY.openOrders.cancel}
        </Button>
      ),
    },
  ];

  return (
    <Card title={PRACTICE_COPY.openOrders.title} flush>
      {error && (
        <p role="alert" className="px-4 pt-3 text-[13px] text-loss-text">
          {error}
        </p>
      )}
      {orders.data ? (
        orders.data.length === 0 ? (
          <EmptyState text={PRACTICE_COPY.openOrders.empty} />
        ) : (
          <DataTable
            caption={PRACTICE_COPY.openOrders.title}
            columns={columns}
            rows={orders.data}
            rowKey={(o) => o.id}
            density="comfortable"
          />
        )
      ) : orders.isPending ? (
        <div className="flex flex-col gap-2 p-4" data-testid="open-orders-loading">
          {[0, 1].map((i) => (
            <Skeleton key={i} w="100%" h={28} />
          ))}
        </div>
      ) : orders.isError ? (
        <div className="p-4">
          <ErrorState error={toAppError(orders.error)} onRetry={() => void orders.refetch()} />
        </div>
      ) : null}
    </Card>
  );
}

const FILL_COLUMNS: readonly DataTableColumn<PaperFill>[] = [
  { key: "at", header: "Time", cell: (f) => fmtWhen(f.at) },
  {
    key: "trade",
    header: "Trade",
    cell: (f) => (
      <span className="text-text">
        {f.side === "BUY" ? "Bought" : "Sold"}{" "}
        <span className="font-num whitespace-pre">{f.symbol}</span>
      </span>
    ),
  },
  { key: "qty", header: "Shares", numeric: true, cell: (f) => fmtQty(f.quantity) },
  { key: "price", header: "Price", numeric: true, cell: (f) => fmtPrice(f.price) },
];

function FillsCard() {
  const fills = usePaperFills();
  return (
    <Card title={PRACTICE_COPY.fills.title} flush>
      {fills.data ? (
        fills.data.items.length === 0 ? (
          <EmptyState text={PRACTICE_COPY.fills.empty} />
        ) : (
          <DataTable
            caption={PRACTICE_COPY.fills.title}
            columns={FILL_COLUMNS}
            rows={fills.data.items}
            rowKey={(f) => f.id}
            maxHeight="420px"
          />
        )
      ) : fills.isPending ? (
        <div className="flex flex-col gap-2 p-4" data-testid="fills-loading">
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} w="100%" h={28} />
          ))}
        </div>
      ) : fills.isError ? (
        <div className="p-4">
          <ErrorState error={toAppError(fills.error)} onRetry={() => void fills.refetch()} />
        </div>
      ) : null}
    </Card>
  );
}

/**
 * "Reset practice account…" (secondary). Rust's `paper_reset_account` takes the new
 * starting cash and raises the native confirm itself, so the amount is chosen first (the
 * spec's order is confirm, then amount; see UI_SPEC §10.7 as built).
 */
function ResetCard({ startingCash }: { startingCash: string }) {
  const id = useId();
  const refresh = useRefreshPaper();
  const [open, setOpen] = useState(false);
  const [amount, setAmount] = useState(startingCash);
  const [fieldError, setFieldError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const [busy, setBusy] = useState(false);

  function start() {
    setAmount(/^\d+$/.test(startingCash) ? startingCash : DEFAULT_PRACTICE_AMOUNT);
    setFieldError(null);
    setError(null);
    setDone(false);
    setOpen(true);
  }

  async function reset() {
    setError(null);
    const local = practiceAmountError(amount);
    setFieldError(local);
    if (local) return;
    setBusy(true);
    try {
      await paperResetAccount(amount);
      setOpen(false);
      setDone(true);
      refresh();
    } catch (e) {
      const err = toAppError(e);
      // The dialog's safe button ("Keep account"): nothing changed, nothing to report.
      if (err.kind === "cancelled_by_user") return;
      const field = startingCashError(err);
      if (field) setFieldError(field);
      else setError(err.message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-3">
      {open ? (
        <Card>
          <div className="flex flex-col gap-4">
            <p className="text-[14px] text-text">{PRACTICE_COPY.reset.lead}</p>
            <AmountField
              id={`${id}-amount`}
              value={amount}
              onChange={setAmount}
              error={fieldError ?? undefined}
              disabled={busy}
            />
            {error && (
              <p role="alert" className="text-[13px] text-loss-text">
                {error}
              </p>
            )}
            <div className="flex gap-2">
              <Button disabled={busy} onClick={() => void reset()}>
                {PRACTICE_COPY.reset.confirm}
              </Button>
              <Button variant="ghost" disabled={busy} onClick={() => setOpen(false)}>
                {PRACTICE_COPY.reset.back}
              </Button>
            </div>
          </div>
        </Card>
      ) : (
        <div>
          <Button onClick={start}>{PRACTICE_COPY.reset.open}</Button>
        </div>
      )}
      {done && (
        <p role="status" className="text-[13px] text-text-2">
          {PRACTICE_COPY.reset.done}
        </p>
      )}
    </div>
  );
}
