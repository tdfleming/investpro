import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Badge, Button, Skeleton } from "../../components";
import { searchInstruments } from "../../lib/ipc";
import { modalOpen } from "../../lib/keyboard";
import { toAppError, type AppError, type InstrumentCore } from "../../lib/types";
import { instrumentPath, instrumentTypeLabel } from "./instrument";

/** Typing pauses this long before a search is sent (task P2-02). */
export const SEARCH_DEBOUNCE_MS = 200;
/** Most rows shown (Rust caps the command at the same number). */
export const MAX_RESULTS = 20;

export const searchKey = (q: string) => ["instrument-search", q] as const;

export function isMacPlatform(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);
}

/** "⌘K" on macOS, "Ctrl+K" elsewhere (UI_SPEC §8). */
export function searchShortcutLabel(mac: boolean = isMacPlatform()): string {
  return mac ? "⌘K" : "Ctrl+K";
}

export function noMatchesText(q: string): string {
  return `No matches for “${q}”.`;
}

/** Compact error state for the popover (UI_SPEC §5: message + request ID + "Retry"). */
function SearchError({ error, onRetry }: { error: AppError; onRetry: () => void }) {
  return (
    <div role="alert" className="flex items-start justify-between gap-3 p-3 text-[13px]">
      <div className="flex min-w-0 flex-col gap-1">
        <span className="text-loss-text">{error.message}</span>
        {error.requestId && (
          <span className="text-[12px] text-muted">
            Request ID:{" "}
            <span className="font-num text-text-2 tabular-nums select-all">{error.requestId}</span>
          </span>
        )}
      </div>
      <Button size="sm" onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}

/** Debounces `value` by `ms`. */
function useDebounced(value: string, ms: number): string {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return debounced;
}

/**
 * Top bar symbol search (UI_SPEC §4, §8): an ARIA 1.2 combobox with a listbox popover.
 * ⌘K / Ctrl+K focuses it from anywhere; typing debounces 200 ms then calls
 * `search_instruments`; ↑/↓ move through results, Enter opens the instrument page,
 * Escape closes the popover. The query is sent exactly as typed (an OSI prefix keeps its
 * spaces), and symbols render monospace with `white-space: pre` (CLAUDE.md rule 6).
 */
export type SearchBoxProps = {
  /**
   * Called with the chosen result instead of opening its instrument page (e.g. the
   * watchlist "Add symbol" search). Default: navigate to `/instrument/:id`.
   */
  onSelect?: (inst: InstrumentCore) => void;
  /** Visually hidden label. Default "Search symbols". */
  label?: string;
  /** Placeholder. Default "Search ⌘K" (or "Search" without the global shortcut). */
  placeholder?: string;
  /** Register the ⌘K / Ctrl+K focus shortcut. Default true; only the top bar uses it. */
  globalShortcut?: boolean;
  /** Width class for the wrapper. Default "w-64". */
  className?: string;
  disabled?: boolean;
  /**
   * Why a result can't be chosen here (e.g. Guided trade: "Not available in Guided mode"),
   * or null. Such rows show the reason and are skipped by Enter and click.
   */
  unavailable?: (inst: InstrumentCore) => string | null;
};

export function SearchBox({
  onSelect,
  label = "Search symbols",
  placeholder,
  globalShortcut = true,
  className = "w-64",
  disabled = false,
  unavailable,
}: SearchBoxProps = {}) {
  const navigate = useNavigate();
  const inputRef = useRef<HTMLInputElement>(null);
  const listId = useId();
  const optionId = (i: number) => `${listId}-opt-${i}`;

  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const debounced = useDebounced(text, SEARCH_DEBOUNCE_MS);
  const hasQuery = debounced.trim() !== "";

  const search = useQuery({
    queryKey: searchKey(debounced),
    queryFn: () => searchInstruments(debounced),
    enabled: hasQuery,
    staleTime: 30_000,
  });
  const results: InstrumentCore[] = hasQuery ? (search.data ?? []).slice(0, MAX_RESULTS) : [];

  // ⌘K / Ctrl+K focuses the search from anywhere in the window.
  useEffect(() => {
    if (!globalShortcut) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k") {
        // P7-05: never pull focus out of an open modal dialog.
        if (modalOpen()) return;
        e.preventDefault();
        inputRef.current?.focus();
        inputRef.current?.select();
        setOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [globalShortcut]);

  const showPopover = open && text.trim() !== "";
  const waiting = text !== debounced || (hasQuery && search.isPending);
  const activeIndex = results.length > 0 ? Math.min(active, results.length - 1) : -1;

  function choose(inst: InstrumentCore) {
    if (unavailable?.(inst)) return;
    setOpen(false);
    setText("");
    if (onSelect) {
      onSelect(inst);
      return;
    }
    inputRef.current?.blur();
    navigate(instrumentPath(inst.id));
  }

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    switch (e.key) {
      case "ArrowDown":
      case "ArrowUp": {
        e.preventDefault();
        setOpen(true);
        if (results.length === 0) return;
        const step = e.key === "ArrowDown" ? 1 : -1;
        setActive((activeIndex + step + results.length) % results.length);
        return;
      }
      case "Enter": {
        // Ignore Enter until the results match what's typed, so it never opens a stale hit.
        if (!showPopover || waiting || activeIndex < 0) return;
        e.preventDefault();
        choose(results[activeIndex]);
        return;
      }
      case "Escape": {
        e.preventDefault();
        if (showPopover) setOpen(false);
        else setText("");
        return;
      }
    }
  }

  return (
    <div className={`relative ${className}`}>
      <label htmlFor={`${listId}-input`} className="sr-only">
        {label}
      </label>
      <input
        ref={inputRef}
        id={`${listId}-input`}
        type="text"
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={showPopover}
        aria-controls={showPopover ? listId : undefined}
        aria-activedescendant={showPopover && activeIndex >= 0 ? optionId(activeIndex) : undefined}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        placeholder={placeholder ?? (globalShortcut ? `Search ${searchShortcutLabel()}` : "Search")}
        disabled={disabled}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          setOpen(true);
          // The top hit of the next result set is highlighted, so Enter opens it.
          setActive(0);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onKeyDown={onKeyDown}
        className="h-8 w-full rounded-sm border border-line bg-bg px-3 text-[13px] text-text placeholder:text-muted transition-colors duration-150 ease-out hover:border-muted"
      />

      {showPopover && (
        <div
          // Keep focus in the input while clicking inside the popover.
          onMouseDown={(e) => e.preventDefault()}
          className="absolute top-[calc(100%+4px)] left-0 z-50 w-[420px] overflow-hidden rounded-md border border-line bg-s1 shadow-lg"
        >
          {waiting && results.length === 0 ? (
            <div aria-label="Searching" className="flex flex-col gap-2 p-3">
              <p className="sr-only">Searching…</p>
              <Skeleton w="100%" h={20} />
              <Skeleton w="100%" h={20} />
              <Skeleton w="70%" h={20} />
            </div>
          ) : search.isError && !waiting ? (
            <SearchError error={toAppError(search.error)} onRetry={() => void search.refetch()} />
          ) : results.length === 0 ? (
            <p role="status" className="p-3 text-[13px] text-muted">
              {noMatchesText(debounced)}
            </p>
          ) : null}

          <ul
            id={listId}
            role="listbox"
            aria-label="Search results"
            hidden={results.length === 0}
            className="max-h-[420px] overflow-y-auto py-1"
          >
            {results.map((inst, i) => {
              const reason = unavailable?.(inst) ?? null;
              return (
                <li
                  key={inst.id}
                  id={optionId(i)}
                  role="option"
                  aria-selected={i === activeIndex}
                  aria-disabled={reason ? true : undefined}
                  onMouseEnter={() => setActive(i)}
                  onClick={() => choose(inst)}
                  className={
                    "flex h-9 items-center gap-3 px-3 text-[13px] " +
                    (reason ? "cursor-not-allowed " : "cursor-pointer ") +
                    (i === activeIndex ? "bg-s3" : "")
                  }
                >
                  <span className="shrink-0 font-num font-semibold whitespace-pre text-text tabular-nums">
                    {inst.symbol}
                  </span>
                  <span className="min-w-0 flex-1 truncate text-text-2">{inst.name ?? ""}</span>
                  {reason ? (
                    <span className="shrink-0 text-[12px] text-muted">{reason}</span>
                  ) : (
                    <Badge tone="neutral">{instrumentTypeLabel(inst.instrument_type)}</Badge>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </div>
  );
}
