// Omni structured action cards and chips (docs/UI_SPEC.md §5.8, SAFETY.md §6, S-13).
//
// Nothing here sends, cancels or changes an order. Every card hands off to the existing
// orders UI: "Open in order ticket" only loads drafts into the ticket batch (the user still
// presses Preview, then Submit, and confirms the native dialog); "Open in replace" opens the
// existing replace mode; "Review cancel…" is the orders feature's own cancel button (Rust
// raises the native dialog, one per order).

import { useQuery } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import { Button, Callout } from "../../components";
import { announce } from "../../lib/announce";
import { fmtQty } from "../../lib/format";
import {
  omniActionToDrafts,
  openChartWindow,
  searchInstruments,
  validateOrder,
} from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type OpenChartAction,
  type OpenEntitlementConsentAction,
  type Order,
  type OrderDraft,
  type PrefillCancelOrder,
  type PrefillModifyOrder,
  type PrefillNewOrder,
  type StructuredActionPart,
  type ValidationResult,
} from "../../lib/types";
import { OMNI_BATCH_FULL, loadOmniDraftsIntoBatch } from "../orders/omniHandoff";
import { orderSummary } from "../orders/orderFormat";
import { CancelOrderButton, replaceBlockedReason } from "../orders/OrderRowActions";
import { BLOCK_REASON_TEXT, opensShort, shortBlocked } from "../orders/ShortCallout";
import { useOpenOrders, useSelectedAccountId } from "../orders/useOrderData";
import { useTicketStore } from "../orders/useTicketStore";
import {
  modifyChangeText,
  modifyChanges,
  parseAction,
  prefillOrderLine,
  timeframeToInterval,
} from "./actionFormat";
import { useOmniStore } from "./omniStore";
import { SCREENERS_PATH, omniScreenerState } from "../screener/omniHandoff";

export const CARD_FOOTNOTE =
  "Omni only fills in the form. Nothing is sent without your preview and system confirmation.";
export const SCREENER_HINT =
  "Opens the screener with these filters. Nothing runs until you press Run.";
export const SUGGESTION_EXPIRED =
  "This suggestion is from an earlier session. Ask Omni again to use it.";
export const ORDER_NOT_OPEN = "This order is no longer open.";
export const UNSUPPORTED = "Unsupported suggestion.";
export const NO_LONGER_MATCHES = "This suggestion no longer matches. Ask Omni again.";
export const CHECKING = "Checking the suggestion…";
export const LOADING_ORDERS = "Loading open orders…";
export const TRY_AGAIN = "Try again";
export const otherAccountText = (a: number) =>
  `This suggestion is for account ${a}. Switch to that account first.`;

export type ActionCardProps = {
  part: StructuredActionPart;
  /**
   * The response that produced the part, when Rust polled it in this session. History
   * messages have none: their PREFILL_ORDER NEW can't be converted (Rust keeps parts per
   * response in memory only).
   */
  responseId: string | null;
  /**
   * The response is final (history messages always are). Rust's conversion is fetched
   * only then, so the card and what Rust converts can't differ.
   */
  final: boolean;
};

function Mono({ children }: { children: string }) {
  // Exact symbol (OSI keeps its spaces): mono + `white-space: pre` (CLAUDE.md rule 6).
  return (
    <span className="font-num text-[13px] whitespace-pre text-text tabular-nums">{children}</span>
  );
}

function ErrorLine({ error }: { error: AppError | string }) {
  const message = typeof error === "string" ? error : error.message;
  return (
    <span role="alert" className="text-[12px] text-loss-text">
      {message}
    </span>
  );
}

function CardShell({
  title,
  children,
  footnote = true,
}: {
  title: string;
  children: ReactNode;
  footnote?: boolean;
}) {
  return (
    <section
      aria-label={title.charAt(0) + title.slice(1).toLowerCase()}
      className="flex flex-col gap-3 rounded-md border border-accent bg-omni-card p-3"
      data-testid="omni-action-card"
    >
      <h3 className="text-[11px] font-semibold tracking-[0.06em] text-accent-text">{title}</h3>
      {children}
      {footnote && <p className="text-[12px] text-muted">{CARD_FOOTNOTE}</p>}
    </section>
  );
}

const chipClass =
  "inline-flex h-8 items-center gap-1.5 self-start rounded-pill border border-line bg-s2 px-3 text-[13px] text-text transition-colors duration-150 ease-out hover:bg-s3";

// ---- PREFILL_ORDER NEW ------------------------------------------------------------------

type DraftCheck = { drafts: OrderDraft[]; checks: ValidationResult[] };

/** Rust's drafts for the action, each validated (read-only) for the short warning. */
function useDraftCheck(responseId: string | null, actionId: string, final: boolean) {
  const accountId = useSelectedAccountId();
  return useQuery({
    queryKey: ["omni", "drafts", accountId, responseId, actionId],
    enabled: responseId !== null && final && accountId !== undefined,
    staleTime: Infinity,
    retry: false,
    queryFn: async (): Promise<DraftCheck> => {
      const result = await omniActionToDrafts(accountId ?? 0, responseId ?? "", actionId);
      if (!Array.isArray(result)) {
        throw { kind: "internal", message: "Omni's suggestion isn't a new order." } as AppError;
      }
      const checks = await Promise.all(result.map((d) => validateOrder(d)));
      return { drafts: result, checks };
    },
  });
}

function shortWarning(check: ValidationResult, symbol: string): ReactNode {
  if (shortBlocked(check.short)) {
    const reason = check.short?.blockReason
      ? BLOCK_REASON_TEXT[check.short.blockReason]
      : BLOCK_REASON_TEXT.unknown_shortability;
    return (
      <Callout tone="loss" data-testid="omni-short-warning">
        Can't short <Mono>{symbol}</Mono>: {reason}.
      </Callout>
    );
  }
  if (opensShort(check.short)) {
    return (
      <Callout tone="live" data-testid="omni-short-warning">
        This opens a short of {fmtQty(check.short.shortQty)} shares.
      </Callout>
    );
  }
  return null;
}

function PrefillNewCard({
  orders,
  part,
  responseId,
  final,
}: {
  orders: PrefillNewOrder[];
  part: StructuredActionPart;
  responseId: string | null;
  final: boolean;
}) {
  const navigate = useNavigate();
  const check = useDraftCheck(responseId, part.action_id, final);
  const [dismissed, setDismissed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [notAdded, setNotAdded] = useState<{ symbol: string; reason: string }[]>([]);
  const [error, setError] = useState<AppError | string | null>(null);

  if (dismissed) {
    return <p className="text-[12px] text-muted">Suggested order dismissed.</p>;
  }

  async function onOpen() {
    if (busy || !check.data) return;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const result = await loadOmniDraftsIntoBatch(check.data.drafts);
      setNotAdded(result.notAdded.map((n) => ({ symbol: n.draft.symbol, reason: n.reason })));
      if (result.batchFull) setError(OMNI_BATCH_FULL);
      if (result.added.length > 0) {
        const n = result.added.length;
        const text = `Added ${n} order${n === 1 ? "" : "s"} to the batch. Preview, then submit to send.`;
        setNote(text);
        announce(text);
        navigate("/orders");
      }
    } catch (e) {
      setError(toAppError(e));
    } finally {
      setBusy(false);
    }
  }

  const lines = orders.map(prefillOrderLine);
  const disabled = responseId === null || !check.data || busy;

  return (
    <CardShell title="SUGGESTED ORDER">
      <ul className="flex flex-col gap-1" aria-label="Suggested orders">
        {lines.map((line, i) => (
          <li key={i}>
            <Mono>{line}</Mono>
          </li>
        ))}
      </ul>
      {check.data?.checks.map((c, i) => (
        <div key={i}>{shortWarning(c, check.data.drafts[i]?.symbol ?? "")}</div>
      ))}
      {responseId === null && <p className="text-[12px] text-muted">{SUGGESTION_EXPIRED}</p>}
      {check.isError && <ErrorLine error={toAppError(check.error)} />}
      <RetryButton
        onRetry={
          check.isError && toAppError(check.error).kind !== "validation"
            ? () => void check.refetch()
            : undefined
        }
      />
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" size="sm" disabled={disabled} onClick={() => void onOpen()}>
          {busy ? "Opening…" : "Open in order ticket"}
        </Button>
        <Button variant="secondary" size="sm" onClick={() => setDismissed(true)}>
          Dismiss
        </Button>
      </div>
      {note && (
        <p role="status" className="text-[12px] text-text-2">
          {note}
        </p>
      )}
      {notAdded.map((n, i) => (
        <span key={i} role="alert" className="text-[12px] text-loss-text">
          Not added: <Mono>{n.symbol}</Mono> — {n.reason}
        </span>
      ))}
      {error && <ErrorLine error={error} />}
    </CardShell>
  );
}

// ---- PREFILL_ORDER MODIFY / CANCEL -----------------------------------------------------

function useOpenOrder(orderId: string) {
  const accountId = useSelectedAccountId();
  const open = useOpenOrders(accountId);
  return {
    order: open.data?.find((o) => o.id === orderId),
    loaded: open.data !== undefined,
    error: open.isError && open.data === undefined ? toAppError(open.error) : undefined,
    retry: () => void open.refetch(),
  };
}

/**
 * Which orders Rust says the action names, for a response polled this session (Rust also
 * refuses a response stored under another account, or an action for another account).
 * Fetched once the response is final.
 */
function useActionTargets(responseId: string | null, actionId: string, final: boolean) {
  const accountId = useSelectedAccountId();
  return useQuery({
    queryKey: ["omni", "targets", accountId, responseId, actionId],
    enabled: responseId !== null && final && accountId !== undefined,
    staleTime: Infinity,
    retry: false,
    queryFn: async () => {
      const result = await omniActionToDrafts(accountId ?? 0, responseId ?? "", actionId);
      if (Array.isArray(result)) {
        throw { kind: "internal", message: NO_LONGER_MATCHES } as AppError;
      }
      return result;
    },
  });
}

/**
 * Why a MODIFY / CANCEL row's button is disabled, or undefined when it may be pressed.
 * Checks, in order: the action's account (TypeScript check, the only one for history
 * suggestions), Rust's conversion (live suggestions), then the open orders.
 */
function useTargetBlock({
  kind,
  orderId,
  itemAccount,
  responseId,
  actionId,
  final,
}: {
  kind: "modify" | "cancel";
  orderId: string;
  itemAccount: number | null | undefined;
  responseId: string | null;
  actionId: string;
  final: boolean;
}): { order: Order | undefined; block: string | undefined; retry: (() => void) | undefined } {
  const accountId = useSelectedAccountId();
  const open = useOpenOrder(orderId);
  const targets = useActionTargets(responseId, actionId, final);
  let block: string | undefined;
  let retry: (() => void) | undefined;
  if (typeof itemAccount === "number" && itemAccount !== accountId) {
    block = otherAccountText(itemAccount);
  } else if (responseId !== null) {
    if (targets.isError) {
      const error = toAppError(targets.error);
      block = error.message;
      // A refusal (validation) won't change by asking again; anything else may.
      // Retrying runs the same query: same account, same final response.
      if (error.kind !== "validation") retry = () => void targets.refetch();
    } else if (!targets.data) {
      block = CHECKING;
    } else if (targets.data.kind !== kind || !targets.data.orderIds.includes(orderId)) {
      block = NO_LONGER_MATCHES;
    }
  }
  if (block === undefined) {
    if (open.error) {
      block = open.error.message;
      retry = open.retry;
    } else if (!open.loaded) block = LOADING_ORDERS;
    else if (!open.order) block = ORDER_NOT_OPEN;
  }
  return { order: open.order, block, retry };
}

function RetryButton({ onRetry }: { onRetry: (() => void) | undefined }) {
  if (!onRetry) return null;
  return (
    <Button variant="secondary" size="sm" className="self-start" onClick={onRetry}>
      {TRY_AGAIN}
    </Button>
  );
}

function ModifyRow({
  item,
  part,
  responseId,
  final,
}: {
  item: PrefillModifyOrder;
  part: StructuredActionPart;
  responseId: string | null;
  final: boolean;
}) {
  const navigate = useNavigate();
  const openReplace = useTicketStore((s) => s.openReplace);
  const { order, block, retry } = useTargetBlock({
    kind: "modify",
    orderId: item.order_id,
    itemAccount: item.account_id,
    responseId,
    actionId: part.action_id,
    final,
  });
  const blocked = block ?? (order ? replaceBlockedReason(order) : undefined);

  function onOpen() {
    if (!order || blocked) return;
    // Only string changes reach the replace form (parseAction refused numbers).
    openReplace(order, modifyChanges(item));
    navigate("/orders");
  }

  const summary = order ? orderSummary(order) : item.order_id;
  return (
    <li className="flex flex-col gap-1.5">
      <Mono>{summary}</Mono>
      <span className="text-[12px] text-text-2">Change: {modifyChangeText(item)}</span>
      <Button
        variant="primary"
        size="sm"
        className="self-start"
        disabled={!order || blocked !== undefined}
        title={blocked}
        aria-label={`Open in replace ${summary}`}
        onClick={onOpen}
      >
        Open in replace
      </Button>
      {blocked && <span className="text-[12px] text-muted">{blocked}</span>}
      <RetryButton onRetry={retry} />
    </li>
  );
}

function CancelRow({
  item,
  part,
  responseId,
  final,
}: {
  item: PrefillCancelOrder;
  part: StructuredActionPart;
  responseId: string | null;
  final: boolean;
}) {
  const { order, block, retry } = useTargetBlock({
    kind: "cancel",
    orderId: item.order_id,
    itemAccount: item.account_id,
    responseId,
    actionId: part.action_id,
    final,
  });
  const summary = order ? orderSummary(order) : item.order_id;
  const pending =
    order?.status === "PENDING_CANCEL" ? "A cancel is pending for this order" : undefined;
  const reason = block ?? pending;
  return (
    <li className="flex flex-col gap-1.5">
      <Mono>{summary}</Mono>
      {/* The orders feature's cancel path: Rust raises the native dialog, one per order. */}
      <CancelOrderButton
        orderId={item.order_id}
        summary={summary}
        label="Review cancel…"
        disabledReason={reason}
      />
      {block && <span className="text-[12px] text-muted">{block}</span>}
      <RetryButton onRetry={retry} />
    </li>
  );
}

// ---- Chips --------------------------------------------------------------------------------

function ChartChip({ action }: { action: OpenChartAction }) {
  const [error, setError] = useState<AppError | null>(null);
  const [busy, setBusy] = useState(false);

  async function onOpen() {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      // Omni gives only the symbol; the chart needs the listing venue (read-only lookup).
      const results = await searchInstruments(action.symbol);
      const match = results.find((r) => r.symbol === action.symbol);
      await openChartWindow(
        action.symbol,
        match?.venue ?? "",
        timeframeToInterval(action.timeframe),
      );
    } catch (e) {
      setError(toAppError(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-1">
      <button type="button" className={chipClass} disabled={busy} onClick={() => void onOpen()}>
        Open <span className="font-num whitespace-pre">{action.symbol}</span> chart
      </button>
      {error && <ErrorLine error={error} />}
    </div>
  );
}

function ScreenerChip({ action }: { action: Record<string, unknown> }) {
  // SAFETY.md §6: opens /screeners with the filters loaded, NOT run. Read-only: nothing
  // is sent; the screener page maps the filters against the catalog.
  const navigate = useNavigate();
  return (
    <button
      type="button"
      className={chipClass}
      title={SCREENER_HINT}
      onClick={() => navigate(SCREENERS_PATH, { state: omniScreenerState(action) })}
    >
      Open screener
    </button>
  );
}

function ConsentCard({ action }: { action: OpenEntitlementConsentAction }) {
  const showConsent = useOmniStore((s) => s.showConsent);
  return (
    <CardShell title="ACCOUNT ACCESS" footnote={false}>
      <p className="text-[13px] text-text-2">{action.reason}</p>
      <Button variant="primary" size="sm" className="self-start" onClick={showConsent}>
        Review and enable…
      </Button>
    </CardShell>
  );
}

// ---- Dispatcher ---------------------------------------------------------------------------

function Unsupported() {
  return (
    <p className="text-[12px] text-muted" data-testid="omni-unsupported">
      {UNSUPPORTED}
    </p>
  );
}

export function ActionCard({ part, responseId, final }: ActionCardProps) {
  const parsed = parseAction(part.action);
  switch (parsed.kind) {
    case "prefill_order": {
      const a = parsed.action;
      switch (a.action_type) {
        case "NEW":
          return (
            <PrefillNewCard orders={a.orders} part={part} responseId={responseId} final={final} />
          );
        case "MODIFY":
          return (
            <CardShell title="SUGGESTED CHANGE">
              <ul className="flex flex-col gap-3" aria-label="Suggested changes">
                {a.orders.map((o, i) => (
                  <ModifyRow
                    key={`${o.order_id}-${i}`}
                    item={o}
                    part={part}
                    responseId={responseId}
                    final={final}
                  />
                ))}
              </ul>
            </CardShell>
          );
        case "CANCEL":
          return (
            <CardShell title="SUGGESTED CANCEL">
              <ul className="flex flex-col gap-3" aria-label="Suggested cancels">
                {a.orders.map((o, i) => (
                  <CancelRow
                    key={`${o.order_id}-${i}`}
                    item={o}
                    part={part}
                    responseId={responseId}
                    final={final}
                  />
                ))}
              </ul>
            </CardShell>
          );
        default:
          return <Unsupported />;
      }
    }
    case "open_chart":
      return <ChartChip action={parsed.action} />;
    case "open_screener":
      return <ScreenerChip action={parsed.action} />;
    case "open_entitlement_consent":
      return <ConsentCard action={parsed.action} />;
    default:
      return <Unsupported />;
  }
}
