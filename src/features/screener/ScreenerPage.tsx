// Screeners (`/screeners`, `/screeners/:id`; UI_SPEC §5.6, tasks P5-01, P5-02): saved
// screeners on the left; the catalog-driven filter builder and the results on the right.
//
// - `/screeners/:id` loads a saved screener and runs it.
// - An Omni OPEN_SCREENER action arrives as location state: its filters are loaded but
//   NOT run (SAFETY.md §6); anything the builder can't show is listed as ignored.
// - Everything here is read-only or saved-screener CRUD; nothing touches orders.

import { useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useLocation, useNavigate, useParams } from "react-router-dom";
import {
  Button,
  Callout,
  Card,
  EmptyState,
  ErrorState,
  Field,
  Skeleton,
  TextInput,
} from "../../components";
import { cx } from "../../components/cx";
import { announce } from "../../lib/announce";
import { deleteSavedScreener, runScreener, saveScreener, updateSavedScreener } from "../../lib/ipc";
import { useReturnFocus } from "../../lib/useReturnFocus";
import {
  toAppError,
  type AppError,
  type ScreenerEntry,
  type ScreenerFieldRef,
  type ScreenerPage as Page,
  type ScreenerSearchRequest,
  type ScreenerSort,
} from "../../lib/types";
import { FilterRow } from "./FilterRow";
import {
  catalogInfo,
  loadScreener,
  newRow,
  rowErrors,
  rowsToFilters,
  screenerSignature,
  serverRowErrors,
  type BuilderRow,
  type CatalogInfo,
  type LoadedScreener,
} from "./model";
import { readOmniScreener } from "./omniHandoff";
import { savedScreenersKey, screenerPath, useSavedScreeners, useScreenerCatalog } from "./queries";
import { ResultsTable, toResultRow, type ResultRow } from "./ResultsTable";
import { SendToWatchlist } from "./SendToWatchlist";

export const NO_SAVED_TEXT = "No saved screeners yet. Build one and press Save screener.";
export const BEFORE_RUN_TEXT = "Add filters and press Run to see matching instruments.";
export const NO_RESULTS_TEXT = "No instruments match these filters.";
export const FROM_OMNI_TEXT = "Loaded from Omni. Review the filters, then press Run.";
export const NOT_FOUND_TEXT = "That saved screener wasn't found. It may have been deleted.";

function ActionError({ error }: { error: AppError }) {
  return (
    <div role="alert" className="flex flex-col gap-1 text-[13px] text-loss-text">
      <p>{error.message}</p>
      {error.requestId && (
        <p className="text-[12px] text-muted">
          Request ID:{" "}
          <span className="font-num text-text-2 tabular-nums select-all">{error.requestId}</span>
        </p>
      )}
    </div>
  );
}

export function ScreenerPage() {
  const { id } = useParams<{ id: string }>();
  const location = useLocation();
  const catalog = useScreenerCatalog();
  const saved = useSavedScreeners();
  const info = useMemo(() => (catalog.data ? catalogInfo(catalog.data) : null), [catalog.data]);
  const omni = readOmniScreener(location.state);

  let body;
  if (catalog.isPending) {
    body = (
      <Card title="Filters">
        <div className="flex flex-col gap-2" data-testid="catalog-loading">
          {[0, 1].map((i) => (
            <Skeleton key={i} w="100%" h={56} />
          ))}
        </div>
      </Card>
    );
  } else if (catalog.isError || !info) {
    body = (
      <Card title="Filters">
        <ErrorState error={toAppError(catalog.error)} onRetry={() => void catalog.refetch()} />
      </Card>
    );
  } else if (id !== undefined) {
    const entry = saved.data?.find((s) => s.id === id);
    if (saved.isPending) {
      body = (
        <Card title={<Skeleton w={160} h={18} />}>
          <Skeleton w="100%" h={56} />
        </Card>
      );
    } else if (saved.isError) {
      body = (
        <Card title="Saved screener">
          <ErrorState error={toAppError(saved.error)} onRetry={() => void saved.refetch()} />
        </Card>
      );
    } else if (!entry) {
      body = (
        <Card title="Saved screener">
          <EmptyState
            text={NOT_FOUND_TEXT}
            action={
              <Link to={screenerPath()} className="text-[14px] text-accent-text underline">
                New screener
              </Link>
            }
          />
        </Card>
      );
    } else {
      body = (
        <Workspace
          key={`saved:${entry.id}`}
          info={info}
          entry={entry}
          initial={loadScreener(entry, info)}
          autoRun
        />
      );
    }
  } else if (omni.found) {
    body = (
      <Workspace
        key={`omni:${location.key}`}
        info={info}
        initial={loadScreener(omni.action, info)}
        notice={FROM_OMNI_TEXT}
      />
    );
  } else {
    body = (
      <Workspace
        key="new"
        info={info}
        initial={{ rows: [newRow()], sorts: [], columns: undefined, ignored: [] }}
      />
    );
  }

  return (
    <section aria-labelledby="screeners-title" className="flex flex-col gap-6">
      <h1 id="screeners-title" className="text-[22px] font-bold text-text">
        Screeners
      </h1>
      <div className="grid gap-6 lg:grid-cols-[260px_minmax(0,1fr)]">
        <Card title="Saved screeners">
          <SavedList
            list={saved.data}
            isPending={saved.isPending}
            error={saved.isError ? toAppError(saved.error) : null}
            onRetry={() => void saved.refetch()}
            selectedId={id}
          />
        </Card>
        <div className="flex min-w-0 flex-col gap-6">{body}</div>
      </div>
    </section>
  );
}

type SavedListProps = {
  list: ScreenerEntry[] | undefined;
  isPending: boolean;
  error: AppError | null;
  onRetry: () => void;
  selectedId: string | undefined;
};

function SavedList({ list, isPending, error, onRetry, selectedId }: SavedListProps) {
  const linkClass = (active: boolean) =>
    cx(
      "block truncate rounded-sm px-3 py-1.5 text-[14px] transition-colors duration-150 ease-out",
      active ? "bg-s3 font-semibold text-text" : "text-text-2 hover:bg-s2 hover:text-text",
    );
  return (
    <div className="flex flex-col gap-3">
      <Link to={screenerPath()} className={linkClass(selectedId === undefined)}>
        New screener
      </Link>
      {isPending ? (
        <div className="flex flex-col gap-2" data-testid="saved-loading">
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} w="100%" h={32} />
          ))}
        </div>
      ) : error ? (
        <ErrorState error={error} onRetry={onRetry} />
      ) : !list || list.length === 0 ? (
        <p className="px-3 text-[13px] text-muted">{NO_SAVED_TEXT}</p>
      ) : (
        <nav aria-label="Saved screeners">
          <ul className="m-0 flex list-none flex-col gap-1 p-0">
            {list.map((s) => (
              <li key={s.id}>
                <Link
                  to={screenerPath(s.id)}
                  aria-current={s.id === selectedId ? "page" : undefined}
                  className={linkClass(s.id === selectedId)}
                >
                  {s.name}
                </Link>
              </li>
            ))}
          </ul>
        </nav>
      )}
    </div>
  );
}

// ---- Workspace: builder + results --------------------------------------------------------

type Results = {
  rows: ResultRow[];
  nextPageToken?: string;
  totalItems?: number;
  /** The exact request that produced these rows; "Load more" repeats it with the token. */
  request: ScreenerSearchRequest;
  /** Which run these rows belong to (a later run makes older responses stale). */
  runId: number;
};

type WorkspaceProps = {
  info: CatalogInfo;
  initial: LoadedScreener;
  /** The saved screener being edited, if any. */
  entry?: ScreenerEntry;
  autoRun?: boolean;
  notice?: string;
};

function Workspace({ info, initial, entry, autoRun = false, notice }: WorkspaceProps) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [rows, setRows] = useState<BuilderRow[]>(() =>
    initial.rows.length > 0 ? initial.rows : [newRow()],
  );
  const [sorts, setSorts] = useState<ScreenerSort[]>(initial.sorts);
  const columns: ScreenerFieldRef[] | undefined = initial.columns;
  const [showErrors, setShowErrors] = useState(
    () => autoRun && rowErrors(initial.rows, info).size > 0,
  );
  const [serverErrors, setServerErrors] = useState<Map<number, string>>(new Map());
  const [results, setResults] = useState<Results | null>(null);
  const [sending, setSending] = useState(false);
  const [nameForm, setNameForm] = useState<null | "new" | "rename">(null);
  const [baseline, setBaseline] = useState(() =>
    entry ? screenerSignature(rowsToFilters(initial.rows), initial.sorts, initial.columns) : "",
  );

  const filters = rowsToFilters(rows);
  const signature = screenerSignature(filters, sorts, columns);
  const dirty = entry !== undefined && signature !== baseline;
  const clientErrors = rowErrors(rows, info);
  const errors = new Map([
    ...(showErrors ? clientErrors : new Map<number, string>()),
    ...serverErrors,
  ]);

  const request = (sortsNow: ScreenerSort[]): ScreenerSearchRequest => ({
    filters: rowsToFilters(rows),
    ...(sortsNow.length > 0 ? { sorts: sortsNow } : {}),
    ...(columns ? { columns } : {}),
  });

  // Bumped by every run: a response (run or "Load more") from an older run is ignored.
  const runSeq = useRef(0);

  const run = useMutation({
    mutationFn: async (sortsNow: ScreenerSort[]) => {
      const req = request(sortsNow);
      runSeq.current += 1;
      const runId = runSeq.current;
      const page = await runScreener(req);
      return { page, req, runId };
    },
    onSuccess: ({
      page,
      req,
      runId,
    }: {
      page: Page;
      req: ScreenerSearchRequest;
      runId: number;
    }) => {
      if (runId !== runSeq.current) return;
      const next: Results = {
        rows: page.rows.map(toResultRow),
        nextPageToken: page.nextPageToken,
        totalItems: page.totalItems,
        request: req,
        runId,
      };
      setResults(next);
      setSending(false);
      announce(
        next.rows.length === 0
          ? NO_RESULTS_TEXT
          : `${next.totalItems ?? next.rows.length} instruments match.`,
      );
    },
    onError: (e) => setServerErrors(serverRowErrors(toAppError(e).details)),
  });

  // "Load more" repeats the request that produced the rows on screen (never the builder's
  // current, possibly edited, state) with the page token.
  const more = useMutation({
    mutationFn: async (from: Results) => {
      const page = await runScreener({ ...from.request, page_token: from.nextPageToken ?? "" });
      return { page, runId: from.runId };
    },
    onSuccess: ({ page, runId }: { page: Page; runId: number }) => {
      if (runId !== runSeq.current) return;
      setResults((prev) => {
        if (!prev || prev.runId !== runId) return prev;
        // Results can shuffle between pages (spec): drop instruments already shown.
        const have = new Set(prev.rows.map((r) => r.instrumentId));
        const added = page.rows.map(toResultRow).filter((r) => !have.has(r.instrumentId));
        return {
          ...prev,
          rows: [...prev.rows, ...added],
          nextPageToken: page.nextPageToken,
          totalItems: page.totalItems ?? prev.totalItems,
        };
      });
    },
  });

  function doRun(sortsNow: ScreenerSort[] = sorts) {
    setShowErrors(true);
    setServerErrors(new Map());
    if (rowErrors(rows, info).size > 0) return;
    more.reset();
    run.mutate(sortsNow);
  }

  // A saved screener runs when opened (Omni suggestions never do: SAFETY.md §6).
  const autoRan = useRef(false);
  useEffect(() => {
    if (autoRun && !autoRan.current) {
      autoRan.current = true;
      // An invalid saved screener shows its errors instead (see `showErrors`'s initial value).
      if (rowErrors(rows, info).size === 0) run.mutate(sorts);
    }
    // Only once per mounted screener.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const updateRow = (i: number, row: BuilderRow) => {
    setRows((rs) => rs.map((r, j) => (j === i ? row : r)));
    setServerErrors(new Map());
  };
  const removeRow = (i: number) => {
    setRows((rs) => rs.filter((_, j) => j !== i));
    setServerErrors(new Map());
  };

  // ---- saved-screener actions ----
  const refreshSaved = () => queryClient.invalidateQueries({ queryKey: savedScreenersKey });
  const create = useMutation({
    mutationFn: (name: string) =>
      saveScreener({
        name,
        filters,
        ...(sorts.length > 0 ? { sorts } : {}),
        ...(columns ? { columns } : {}),
      }),
    onSuccess: async (created) => {
      setNameForm(null);
      announce(`Saved screener ${created.name}.`);
      await refreshSaved();
      navigate(screenerPath(created.id));
    },
  });
  const update = useMutation({
    mutationFn: () =>
      updateSavedScreener(entry?.id ?? "", {
        filters,
        sorts,
        columns: columns ?? [],
      }),
    onSuccess: async (updated) => {
      setBaseline(signature);
      announce(`Saved changes to ${updated.name}.`);
      await refreshSaved();
    },
  });
  const rename = useMutation({
    mutationFn: (name: string) => updateSavedScreener(entry?.id ?? "", { name }),
    onSuccess: async (updated) => {
      setNameForm(null);
      announce(`Renamed to ${updated.name}.`);
      await refreshSaved();
    },
  });
  const del = useMutation({
    // Rust raises the native confirm; the safe button rejects with `cancelled_by_user`.
    mutationFn: () => deleteSavedScreener(entry?.id ?? ""),
    onSuccess: async () => {
      await refreshSaved();
      navigate(screenerPath(), { replace: true });
    },
  });
  const saveErrors = [create, update, rename, del]
    .filter((m) => m.isError)
    .map((m) => toAppError(m.error))
    .filter((e) => e.kind !== "cancelled_by_user");
  const resetSaveErrors = () => [create, update, rename, del].forEach((m) => m.reset());

  const runError = run.isError ? toAppError(run.error) : null;
  const runErrorIsRows = runError?.kind === "validation" && serverErrors.size > 0;

  return (
    <>
      <Card
        title={entry ? entry.name : "Filters"}
        actions={
          <>
            {dirty && <span className="text-[12px] text-live">Unsaved changes</span>}
            {entry ? (
              <>
                <Button
                  size="sm"
                  disabled={!dirty || update.isPending}
                  onClick={() => {
                    resetSaveErrors();
                    setShowErrors(true);
                    if (clientErrors.size === 0) update.mutate();
                  }}
                >
                  Save changes
                </Button>
                <Button size="sm" onClick={() => setNameForm("rename")}>
                  Rename…
                </Button>
                <Button size="sm" onClick={() => setNameForm("new")}>
                  Save as new…
                </Button>
                <Button
                  size="sm"
                  disabled={del.isPending}
                  onClick={() => {
                    resetSaveErrors();
                    del.mutate();
                  }}
                >
                  Delete screener
                </Button>
              </>
            ) : (
              <Button size="sm" onClick={() => setNameForm("new")}>
                Save screener
              </Button>
            )}
          </>
        }
      >
        <div className="flex flex-col gap-3">
          {notice && (
            <Callout tone="info" data-testid="screener-notice">
              {notice}
            </Callout>
          )}
          {initial.ignored.length > 0 && (
            <Callout
              tone="live"
              title="Some parts couldn't be loaded and were left out:"
              data-testid="screener-ignored"
            >
              <ul className="list-disc pl-4">
                {initial.ignored.map((m, i) => (
                  <li key={i}>{m}</li>
                ))}
              </ul>
            </Callout>
          )}
          {nameForm && (
            <NameForm
              mode={nameForm}
              initialName={nameForm === "rename" ? (entry?.name ?? "") : ""}
              pending={create.isPending || rename.isPending}
              error={(nameForm === "new" ? create.error : rename.error) ?? null}
              onCancel={() => {
                setNameForm(null);
                create.reset();
                rename.reset();
              }}
              onSubmit={(name) => {
                resetSaveErrors();
                if (nameForm === "rename") {
                  rename.mutate(name);
                } else {
                  setShowErrors(true);
                  if (clientErrors.size === 0) create.mutate(name);
                }
              }}
            />
          )}
          {saveErrors
            .filter((e) => !(nameForm && e.details?.name))
            .map((e, i) => (
              <ActionError key={i} error={e} />
            ))}
          {rows.length === 0 && (
            <p className="text-[13px] text-muted">No filters: Run lists every instrument.</p>
          )}
          {rows.map((row, i) => (
            <FilterRow
              key={row.id}
              row={row}
              index={i}
              info={info}
              error={errors.get(i)}
              onChange={(r) => updateRow(i, r)}
              onRemove={() => removeRow(i)}
            />
          ))}
          <div className="flex items-center gap-3">
            <Button onClick={() => setRows((rs) => [...rs, newRow()])}>Add filter</Button>
            <Button variant="primary" disabled={run.isPending} onClick={() => doRun()}>
              {run.isPending ? "Running…" : "Run"}
            </Button>
            {sorts.length > 0 && (
              <span className="text-[12px] text-muted">Sorted by {sortLabel(sorts[0], info)}</span>
            )}
          </div>
        </div>
      </Card>

      <Card
        title="Results"
        flush
        actions={
          results && results.rows.length > 0 ? (
            <Button size="sm" onClick={() => setSending((s) => !s)} aria-expanded={sending}>
              Send to watchlist…
            </Button>
          ) : undefined
        }
      >
        {sending && results && (
          <SendToWatchlist
            rows={results.rows}
            hasMore={Boolean(results.nextPageToken)}
            totalItems={results.totalItems}
            onClose={() => setSending(false)}
          />
        )}
        {run.isPending && !results ? (
          <div className="flex flex-col gap-2 p-4" data-testid="results-loading">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} w="100%" h={36} />
            ))}
          </div>
        ) : runError && !runErrorIsRows ? (
          <div className="p-4">
            <ErrorState error={runError} onRetry={() => doRun()} />
          </div>
        ) : runErrorIsRows && !results ? (
          <EmptyState text="Fix the highlighted filters, then press Run." />
        ) : !results ? (
          <EmptyState text={BEFORE_RUN_TEXT} />
        ) : results.rows.length === 0 ? (
          <EmptyState
            text={NO_RESULTS_TEXT}
            action={
              <Button size="sm" onClick={() => setRows((rs) => [...rs, newRow()])}>
                Add filter
              </Button>
            }
          />
        ) : (
          <>
            <ResultsTable
              rows={results.rows}
              sorts={sorts}
              sortDisabled={run.isPending}
              onSort={(field, direction) => {
                const next = [{ field, direction }];
                setSorts(next);
                doRun(next);
              }}
            />
            <div className="flex items-center gap-3 border-t border-line-soft px-4 py-2 text-[12px] text-muted">
              <span aria-live="polite">
                Showing {results.rows.length}
                {results.totalItems !== undefined ? ` of ${results.totalItems}` : ""}
              </span>
              {results.nextPageToken && (
                <Button size="sm" disabled={more.isPending} onClick={() => more.mutate(results)}>
                  {more.isPending ? "Loading…" : "Load more"}
                </Button>
              )}
              {more.isError && (
                <span role="alert" className="text-loss-text">
                  {toAppError(more.error).message}
                </span>
              )}
            </div>
          </>
        )}
      </Card>
    </>
  );
}

function sortLabel(s: ScreenerSort, info: CatalogInfo): string {
  const field = info.byName.get(s.field.name);
  const name = field?.displayName ?? s.field.name;
  return `${name}, ${s.direction === "ASC" ? "ascending" : "descending"}`;
}

type NameFormProps = {
  mode: "new" | "rename";
  initialName: string;
  pending: boolean;
  error: unknown;
  onSubmit: (name: string) => void;
  onCancel: () => void;
};

function NameForm({ mode, initialName, pending, error, onSubmit, onCancel }: NameFormProps) {
  const inputId = useId();
  const [name, setName] = useState(initialName);
  const err = error ? toAppError(error) : null;
  // P7-05: focus goes back to the Save / Rename button when the form closes.
  useReturnFocus();

  function submit(e: FormEvent) {
    e.preventDefault();
    if (name.trim() === "" || pending) return;
    onSubmit(name);
  }

  return (
    <form
      onSubmit={submit}
      className="flex flex-wrap items-end gap-3 rounded-md border border-line-soft bg-s2 p-3"
      aria-label={mode === "rename" ? "Rename screener" : "Save screener"}
      onKeyDown={(e) => {
        // P7-05: Esc cancels, like the Cancel button.
        if (e.key === "Escape" && !pending) {
          e.preventDefault();
          onCancel();
        }
      }}
    >
      <Field
        label={mode === "rename" ? "New name" : "Screener name"}
        id={inputId}
        error={err?.details?.name}
        className="w-72"
      >
        <TextInput
          value={name}
          maxLength={64}
          autoFocus
          onChange={(e) => setName(e.target.value)}
        />
      </Field>
      <Button type="submit" variant="primary" disabled={name.trim() === "" || pending}>
        {mode === "rename" ? "Rename" : "Save"}
      </Button>
      <Button variant="ghost" onClick={onCancel}>
        Cancel
      </Button>
    </form>
  );
}
