// "Send to watchlist…" (P5-02): adds every loaded result to a chosen watchlist with the
// existing watchlist commands, skipping symbols already in it, and reports the counts.
import { useId, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button, Callout, Field, Select } from "../../components";
import { announce } from "../../lib/announce";
import { addWatchlistItem, getWatchlist } from "../../lib/ipc";
import { useReturnFocus } from "../../lib/useReturnFocus";
import { toAppError, type AppError } from "../../lib/types";
import { useWatchlists, watchlistKey } from "../watchlists/queries";
import type { ResultRow } from "./ResultsTable";

/** Rust's message for a 409 on add (commands/watchlists.rs): counted as skipped. */
export const ALREADY_IN_WATCHLIST = "That symbol is already in this watchlist.";

export type SendSummary = {
  watchlistName: string;
  added: number;
  skipped: number;
  failed: { symbol: string; message: string }[];
  /** Not tried because an error made the rest pointless (network, 401, 429…). */
  notTried: number;
};

export function summaryText(s: SendSummary): string {
  const plural = (n: number, one: string, many: string) => (n === 1 ? one : many);
  const parts = [`Added ${s.added} ${plural(s.added, "symbol", "symbols")} to ${s.watchlistName}.`];
  if (s.skipped > 0) parts.push(`Skipped ${s.skipped} already in it.`);
  if (s.failed.length > 0) {
    parts.push(`Couldn't add ${s.failed.length}.`);
  }
  if (s.notTried > 0) parts.push(`${s.notTried} not tried.`);
  return parts.join(" ");
}

/**
 * Adds `rows` to watchlist `id` one at a time (never in parallel, never retried). Rows
 * whose instrument is already listed, or that Rust reports as already there, are skipped.
 */
export async function sendRowsToWatchlist(
  id: string,
  rows: readonly ResultRow[],
  onProgress?: (done: number, total: number) => void,
): Promise<SendSummary> {
  const detail = await getWatchlist(id);
  const present = new Set(detail.items.flatMap((it) => (it.instrument ? [it.instrument.id] : [])));
  const summary: SendSummary = {
    watchlistName: detail.name,
    added: 0,
    skipped: 0,
    failed: [],
    notTried: 0,
  };
  const seen = new Set<string>();
  const todo: ResultRow[] = [];
  for (const r of rows) {
    if (!r.instrumentId) {
      summary.failed.push({ symbol: r.symbol ?? "?", message: "No instrument id in the result." });
    } else if (present.has(r.instrumentId) || seen.has(r.instrumentId)) {
      summary.skipped += 1;
    } else {
      seen.add(r.instrumentId);
      todo.push(r);
    }
  }
  for (let i = 0; i < todo.length; i += 1) {
    const r = todo[i];
    onProgress?.(i, todo.length);
    try {
      // The UUID, not the symbol: unambiguous and never trimmed.
      await addWatchlistItem(id, r.instrumentId ?? "");
      summary.added += 1;
    } catch (e) {
      const err = toAppError(e);
      // 409 = already in the watchlist (Rust maps it to ALREADY_IN_WATCHLIST's text).
      if (err.kind === "api" && err.httpStatus === 409) {
        summary.skipped += 1;
      } else {
        summary.failed.push({ symbol: r.symbol ?? r.instrumentId ?? "?", message: err.message });
        // A refusal for this symbol (api/validation) doesn't stop the rest; anything else
        // (network, 401, 429…) would fail every remaining add too.
        if (err.kind !== "api" && err.kind !== "validation") {
          summary.notTried = todo.length - i - 1;
          break;
        }
      }
    }
  }
  return summary;
}

export type SendToWatchlistProps = {
  rows: readonly ResultRow[];
  /** More results exist than are loaded. */
  hasMore: boolean;
  totalItems?: number;
  onClose: () => void;
};

export function SendToWatchlist({ rows, hasMore, totalItems, onClose }: SendToWatchlistProps) {
  const selectId = useId();
  const queryClient = useQueryClient();
  const lists = useWatchlists();
  const [chosen, setChosen] = useState("");
  const [busy, setBusy] = useState<{ done: number; total: number } | null>(null);
  const [summary, setSummary] = useState<SendSummary | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  // P7-05: closing gives focus back to the "Send to watchlist…" button.
  useReturnFocus();

  const listId = chosen || lists.data?.[0]?.id || "";
  const n = rows.length;

  async function onSend() {
    if (!listId || busy) return;
    setError(null);
    setSummary(null);
    setBusy({ done: 0, total: n });
    try {
      const s = await sendRowsToWatchlist(listId, rows, (done, total) => setBusy({ done, total }));
      setSummary(s);
      announce(summaryText(s));
      await queryClient.invalidateQueries({ queryKey: watchlistKey(listId) });
    } catch (e) {
      setError(toAppError(e));
    } finally {
      setBusy(null);
    }
  }

  if (lists.isSuccess && lists.data.length === 0) {
    return (
      <div className="flex items-center gap-3 border-b border-line-soft px-4 py-3 text-[13px]">
        <p className="text-muted">No watchlists yet. Create one on the Watchlists page first.</p>
        <Button size="sm" variant="ghost" onClick={onClose}>
          Close
        </Button>
      </div>
    );
  }

  return (
    <div
      className="flex flex-col gap-3 border-b border-line-soft px-4 py-3"
      role="group"
      aria-label="Send to watchlist"
      onKeyDown={(e) => {
        // P7-05: Esc closes, like Close (not while adding).
        if (e.key === "Escape" && busy === null) {
          e.preventDefault();
          onClose();
        }
      }}
    >
      <div className="flex flex-wrap items-end gap-3">
        <Field label="Watchlist" id={selectId} className="w-64">
          <Select
            value={listId}
            disabled={!lists.isSuccess || busy !== null}
            options={(lists.data ?? []).map((w) => ({ value: w.id, label: w.name }))}
            onChange={(e) => {
              setChosen(e.target.value);
              setSummary(null);
            }}
          />
        </Field>
        <Button
          variant="primary"
          disabled={!listId || busy !== null || n === 0}
          onClick={() => void onSend()}
        >
          {busy
            ? `Adding ${Math.min(busy.done + 1, busy.total)} of ${busy.total}…`
            : `Add ${n} ${n === 1 ? "symbol" : "symbols"}`}
        </Button>
        <Button variant="ghost" disabled={busy !== null} onClick={onClose}>
          Close
        </Button>
      </div>
      {hasMore && (
        <p className="text-[12px] text-muted">
          Only the {n} loaded results are added
          {totalItems !== undefined ? ` (of ${totalItems})` : ""}. Use Load more to include the
          rest.
        </p>
      )}
      {lists.isError && (
        <p role="alert" className="text-[13px] text-loss-text">
          {toAppError(lists.error).message}
        </p>
      )}
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error.message}
          {error.requestId ? ` (Request ID ${error.requestId})` : ""}
        </p>
      )}
      {summary && (
        <Callout tone={summary.failed.length > 0 ? "live" : "info"} data-testid="send-summary">
          <p>{summaryText(summary)}</p>
          {summary.failed.length > 0 && (
            <ul className="mt-1 list-disc pl-4">
              {summary.failed.map((f, i) => (
                <li key={i}>
                  <span className="font-num whitespace-pre">{f.symbol}</span>: {f.message}
                </li>
              ))}
            </ul>
          )}
        </Callout>
      )}
    </div>
  );
}
