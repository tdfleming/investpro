import { useId, useState, type FormEvent } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "react-router-dom";
import { Button, Card, EmptyState, ErrorState, Field, Skeleton, TextInput } from "../../components";
import { cx } from "../../components/cx";
import {
  addWatchlistItem,
  createWatchlist,
  deleteWatchlist,
  removeWatchlistItem,
} from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type InstrumentCore,
  type WatchlistDetail,
  type WatchlistEntry,
} from "../../lib/types";
import { SearchBox } from "../market/SearchBox";
import { useWatchlist, useWatchlists, watchlistKey, watchlistPath, watchlistsKey } from "./queries";
import { useWatchlistRows, WatchlistTable } from "./WatchlistTable";

export const NO_WATCHLISTS_TEXT = "No watchlists yet. Create one to track symbols.";
export const NO_SYMBOLS_TEXT = "No symbols yet. Use Add symbol to add one.";

/** Inline error for a failed action: message + request ID (UI_SPEC §5 error state). */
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

/**
 * Watchlists (`/watchlists`, `/watchlists/:id`; UI_SPEC §5.6): list of watchlists on the
 * left (create / delete; the API has no rename), the selected watchlist's table on the
 * right. `/watchlists` shows the first one.
 */
export function WatchlistsPage() {
  const { id } = useParams<{ id: string }>();
  const lists = useWatchlists();
  const selectedId = id ?? lists.data?.[0]?.id;

  return (
    <section aria-labelledby="watchlists-title" className="flex flex-col gap-6">
      <h1 id="watchlists-title" className="text-[22px] font-bold text-text">
        Watchlists
      </h1>
      <div className="grid gap-6 lg:grid-cols-[280px_minmax(0,1fr)]">
        <Card title="Your watchlists">
          <div className="flex flex-col gap-4">
            <CreateWatchlistForm />
            <WatchlistNav
              lists={lists.data}
              isPending={lists.isPending}
              error={lists.isError ? toAppError(lists.error) : null}
              onRetry={() => void lists.refetch()}
              selectedId={selectedId}
            />
          </div>
        </Card>
        {selectedId ? (
          <WatchlistView key={selectedId} id={selectedId} />
        ) : lists.isSuccess ? (
          <Card>
            <EmptyState text={NO_WATCHLISTS_TEXT} />
          </Card>
        ) : null}
      </div>
    </section>
  );
}

function CreateWatchlistForm() {
  const inputId = useId();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [name, setName] = useState("");
  const create = useMutation({
    mutationFn: (n: string) => createWatchlist(n),
    onSuccess: async (entry) => {
      setName("");
      await queryClient.invalidateQueries({ queryKey: watchlistsKey });
      navigate(watchlistPath(entry.id));
    },
  });
  const error = create.isError ? toAppError(create.error) : null;
  const fieldError = error?.details?.name;

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (name.trim() === "" || create.isPending) return;
    create.mutate(name);
  }

  return (
    <form onSubmit={onSubmit} className="flex flex-col gap-2" aria-label="Create watchlist">
      <Field label="New watchlist" id={inputId} error={fieldError}>
        <TextInput
          value={name}
          maxLength={64}
          placeholder="Name"
          onChange={(e) => {
            setName(e.target.value);
            if (create.isError) create.reset();
          }}
        />
      </Field>
      {error && !fieldError && <ActionError error={error} />}
      <Button
        type="submit"
        variant="primary"
        disabled={name.trim() === "" || create.isPending}
        className="self-start"
      >
        Create
      </Button>
    </form>
  );
}

type WatchlistNavProps = {
  lists: WatchlistEntry[] | undefined;
  isPending: boolean;
  error: AppError | null;
  onRetry: () => void;
  selectedId: string | undefined;
};

function WatchlistNav({ lists, isPending, error, onRetry, selectedId }: WatchlistNavProps) {
  if (isPending) {
    return (
      <div className="flex flex-col gap-2" data-testid="watchlists-loading">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} w="100%" h={32} />
        ))}
      </div>
    );
  }
  if (error) return <ErrorState error={error} onRetry={onRetry} />;
  if (!lists || lists.length === 0) return null;
  return (
    <nav aria-label="Watchlists">
      <ul className="m-0 flex list-none flex-col gap-1 p-0">
        {lists.map((w) => (
          <li key={w.id}>
            <Link
              to={watchlistPath(w.id)}
              aria-current={w.id === selectedId ? "page" : undefined}
              className={cx(
                "block truncate rounded-sm px-3 py-1.5 text-[14px] transition-colors duration-150 ease-out",
                w.id === selectedId
                  ? "bg-s3 font-semibold text-text"
                  : "text-text-2 hover:bg-s2 hover:text-text",
              )}
            >
              {w.name}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}

function WatchlistView({ id }: { id: string }) {
  const detail = useWatchlist(id);

  if (detail.isPending) {
    return (
      <Card title={<Skeleton w={160} h={18} />}>
        <div className="flex flex-col gap-2" data-testid="watchlist-loading">
          {[0, 1, 2, 3].map((i) => (
            <Skeleton key={i} w="100%" h={36} />
          ))}
        </div>
      </Card>
    );
  }
  if (detail.isError) {
    return (
      <Card title="Watchlist">
        <ErrorState error={toAppError(detail.error)} onRetry={() => void detail.refetch()} />
      </Card>
    );
  }
  return <WatchlistBody detail={detail.data} />;
}

function WatchlistBody({ detail }: { detail: WatchlistDetail }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const rows = useWatchlistRows(`watchlist:${detail.id}`, detail.items);
  const refresh = () => queryClient.invalidateQueries({ queryKey: watchlistKey(detail.id) });

  const add = useMutation({
    mutationFn: (inst: InstrumentCore) => addWatchlistItem(detail.id, inst.id),
    onSuccess: refresh,
  });
  const remove = useMutation({
    mutationFn: (itemId: string) => removeWatchlistItem(detail.id, itemId),
    onSuccess: refresh,
  });
  const del = useMutation({
    // Rust raises the native confirm (IPC.md); the safe button rejects with
    // `cancelled_by_user`, which is not an error to show.
    mutationFn: () => deleteWatchlist(detail.id),
    onSuccess: async () => {
      queryClient.removeQueries({ queryKey: watchlistKey(detail.id) });
      await queryClient.invalidateQueries({ queryKey: watchlistsKey });
      navigate("/watchlists", { replace: true });
    },
  });

  const errors = [add, remove, del]
    .filter((m) => m.isError)
    .map((m) => toAppError(m.error))
    .filter((e) => e.kind !== "cancelled_by_user");

  return (
    <Card
      title={detail.name}
      actions={
        <>
          <SearchBox
            label="Add symbol"
            placeholder="Add symbol"
            globalShortcut={false}
            className="w-56"
            disabled={add.isPending}
            onSelect={(inst) => {
              remove.reset();
              del.reset();
              add.mutate(inst);
            }}
          />
          <Button
            size="sm"
            disabled={del.isPending}
            onClick={() => {
              add.reset();
              remove.reset();
              del.mutate();
            }}
          >
            Delete watchlist
          </Button>
        </>
      }
      flush
    >
      {errors.length > 0 && (
        <div className="border-b border-line-soft px-4 py-3">
          {errors.map((e, i) => (
            <ActionError key={i} error={e} />
          ))}
        </div>
      )}
      {detail.items.length === 0 ? (
        <EmptyState text={NO_SYMBOLS_TEXT} />
      ) : (
        <WatchlistTable
          watchlistName={detail.name}
          rows={rows}
          removingId={remove.isPending ? remove.variables : undefined}
          onRemove={(item) => {
            add.reset();
            del.reset();
            remove.mutate(item.id);
          }}
        />
      )}
    </Card>
  );
}
