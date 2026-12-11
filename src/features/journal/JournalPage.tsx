// Journal (`/journal`; UI_SPEC §10.8, tasks N3-05 and N6-02). Trade entries are
// written by Rust at submit (never here); this screen lists them, filters by money, expands
// one entry, saves the user's reflection (`journal_update` with `outcomeNote` only) and adds
// free notes (`journal_add`). Nothing here can place, change or cancel an order.
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useMemo, useState } from "react";
import {
  Badge,
  Button,
  Card,
  EmptyState,
  ErrorState,
  Field,
  PracticeBadge,
  Segmented,
  Skeleton,
} from "../../components";
import { journalAdd, journalList, journalUpdate } from "../../lib/ipc";
import { toAppError, type JournalEntry, type Money } from "../../lib/types";
import { useModeStore } from "../shell/modeStore";
import { displayName } from "../today/copy";
import { useInstrumentNames } from "../today/queries";
import { REASON_LABEL } from "../trade/copy";
import { FactList } from "../trade/FactList";
import { journalKeyRoot } from "../trade/queries";
import { fmtEntryDate, JOURNAL_COPY, OUTCOME_BADGE } from "./copy";
import { MonthlyReviewCard } from "./MonthlyReviewCard";

type Filter = "all" | Money;

const TEXTAREA =
  "w-full resize-y rounded-sm border border-line bg-bg px-3 py-2 text-[14px] leading-6 text-text hover:border-muted aria-[invalid=true]:border-loss";

export const journalListKey = (filter: Filter) => [...journalKeyRoot, "list", filter] as const;

export function JournalPage() {
  const money = useModeStore((s) => s.state?.money);
  const [filter, setFilter] = useState<Filter>("all");
  const [adding, setAdding] = useState(false);
  const [added, setAdded] = useState(false);
  const list = useInfiniteQuery({
    queryKey: journalListKey(filter),
    queryFn: ({ pageParam }) =>
      journalList({
        ...(filter === "all" ? {} : { money: filter }),
        ...(pageParam ? { pageToken: pageParam } : {}),
      }),
    initialPageParam: "",
    getNextPageParam: (last) => last.nextPageToken,
  });
  const items = useMemo(() => list.data?.pages.flatMap((p) => p.items) ?? [], [list.data]);
  const ids = useMemo(
    () => [...new Set(items.flatMap((e) => (e.instrumentId ? [e.instrumentId] : [])))],
    [items],
  );
  const names = useInstrumentNames(ids);

  return (
    <section aria-labelledby="journal-title" className="flex max-w-3xl flex-col gap-6">
      <header className="flex flex-col gap-2">
        <div className="flex items-center gap-3">
          <h1 id="journal-title" className="text-[22px] font-bold text-text">
            {JOURNAL_COPY.title}
          </h1>
          {money === "practice" && <PracticeBadge />}
        </div>
        <p className="text-[14px] text-text-2">{JOURNAL_COPY.lead}</p>
      </header>

      <div className="flex flex-wrap items-center gap-3">
        <Segmented<Filter>
          ariaLabel={JOURNAL_COPY.filterLabel}
          value={filter}
          onChange={setFilter}
          options={[
            { value: "all", label: JOURNAL_COPY.all },
            { value: "practice", label: JOURNAL_COPY.practice },
            { value: "real", label: JOURNAL_COPY.real },
          ]}
        />
        {!adding && (
          <Button
            variant="secondary"
            size="sm"
            onClick={() => {
              setAdded(false);
              setAdding(true);
            }}
          >
            {JOURNAL_COPY.addNote}
          </Button>
        )}
      </div>

      {adding && money && (
        <AddNoteCard
          money={filter === "all" ? money : filter}
          onDone={(saved) => {
            setAdding(false);
            setAdded(saved);
          }}
        />
      )}
      {added && (
        <p role="status" className="text-[13px] text-text-2">
          {JOURNAL_COPY.noteAdded}
        </p>
      )}

      <MonthlyReviewCard entries={items} filter={filter} />

      {list.isPending ? (
        <div className="flex flex-col gap-2" data-testid="journal-loading">
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} w="100%" h={56} />
          ))}
        </div>
      ) : list.isError ? (
        <ErrorState error={toAppError(list.error)} onRetry={() => void list.refetch()} />
      ) : items.length === 0 ? (
        <EmptyState text={JOURNAL_COPY.empty} />
      ) : (
        <>
          <ul className="flex flex-col gap-2" aria-label={JOURNAL_COPY.title}>
            {items.map((e) => (
              <EntryRow
                key={e.id}
                entry={e}
                name={
                  e.symbol || e.instrumentId
                    ? displayName(e.instrumentId ? names.get(e.instrumentId) : undefined, e.symbol)
                    : ""
                }
              />
            ))}
          </ul>
          {list.hasNextPage && (
            <div>
              <Button
                variant="secondary"
                size="sm"
                disabled={list.isFetchingNextPage}
                onClick={() => void list.fetchNextPage()}
              >
                {JOURNAL_COPY.more}
              </Button>
            </div>
          )}
        </>
      )}
    </section>
  );
}

function EntryRow({ entry, name }: { entry: JournalEntry; name: string }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const trade = entry.kind === "trade";
  const title = trade ? JOURNAL_COPY.trade(entry.side, name) : JOURNAL_COPY.noteTitle;
  const outcome = entry.outcome ? OUTCOME_BADGE[entry.outcome] : null;
  return (
    <li className="rounded-md border border-line bg-s1" data-testid="journal-entry">
      <button
        type="button"
        aria-expanded={open}
        aria-controls={`${id}-details`}
        onClick={() => setOpen((o) => !o)}
        className="flex w-full flex-wrap items-center gap-x-3 gap-y-1 px-4 py-3 text-left"
      >
        <span className="text-[12px] text-muted">{fmtEntryDate(entry.createdAt)}</span>
        <span className="text-[14px] font-semibold text-text">{title}</span>
        {trade && entry.reason && (
          <span className="text-[13px] text-text-2">{REASON_LABEL[entry.reason]}</span>
        )}
        {!trade && entry.note && (
          <span className="min-w-0 flex-1 truncate text-[13px] text-text-2">{entry.note}</span>
        )}
        <span className="ml-auto flex items-center gap-2">
          {outcome && <Badge tone={outcome.tone}>{outcome.text}</Badge>}
          {entry.money === "practice" && <PracticeBadge />}
        </span>
      </button>
      {open && (
        <div
          id={`${id}-details`}
          role="region"
          aria-label={`${JOURNAL_COPY.details}: ${title}`}
          className="flex flex-col gap-3 border-t border-line-soft px-4 py-3"
        >
          {trade ? <TradeDetails entry={entry} name={name} /> : <NoteDetails entry={entry} />}
        </div>
      )}
    </li>
  );
}

function NoteDetails({ entry }: { entry: JournalEntry }) {
  return <p className="text-[14px] whitespace-pre-wrap text-text">{entry.note}</p>;
}

function TradeDetails({ entry, name }: { entry: JournalEntry; name: string }) {
  const figures = [
    entry.priceAtTime ? JOURNAL_COPY.priceAt(entry.priceAtTime) : null,
    entry.quantity ? JOURNAL_COPY.shares(entry.quantity) : null,
    entry.estimatedAmount ? JOURNAL_COPY.amount(entry.estimatedAmount) : null,
  ].filter((x): x is string => x !== null);
  return (
    <>
      {entry.reasonNote && (
        <p className="text-[14px] text-text-2">{JOURNAL_COPY.yourReason(entry.reasonNote)}</p>
      )}
      {entry.reasonTag && entry.reasonTag !== "other" && (
        <p className="text-[13px] text-muted">
          {JOURNAL_COPY.coachReadAs(REASON_LABEL[entry.reasonTag])}
        </p>
      )}
      <div className="flex flex-col gap-2">
        <h3 className="text-[12px] font-semibold text-muted">{JOURNAL_COPY.factsTitle}</h3>
        {entry.facts.length > 0 ? (
          <FactList facts={entry.facts} name={name} label={JOURNAL_COPY.factsTitle} lessonLinks />
        ) : (
          <p className="text-[13px] text-muted">{JOURNAL_COPY.noFacts}</p>
        )}
      </div>
      {entry.coachSummary && (
        <div className="flex flex-col gap-1">
          <h3 className="text-[12px] font-semibold text-muted">{JOURNAL_COPY.coachTitle}</h3>
          {/* Plain text only (§10.8): never parsed or rendered as markup. */}
          <p className="text-[14px] whitespace-pre-wrap text-text-2">{entry.coachSummary}</p>
        </div>
      )}
      {figures.length > 0 && (
        <p className="font-num text-[13px] text-text-2 tabular-nums">{figures.join(" · ")}</p>
      )}
      {entry.planVersion !== undefined && (
        <p className="text-[13px] text-text-2">{JOURNAL_COPY.planVersion(entry.planVersion)}</p>
      )}
      <ReflectionForm entry={entry} />
    </>
  );
}

function ReflectionForm({ entry }: { entry: JournalEntry }) {
  const id = useId();
  const queryClient = useQueryClient();
  const [text, setText] = useState(entry.outcomeNote ?? "");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [saving, setSaving] = useState(false);

  async function save() {
    setError(null);
    setSaved(false);
    setSaving(true);
    try {
      // Only the reflection: reason, facts, prices and links can't change (IPC.md).
      await journalUpdate(entry.id, { outcomeNote: text });
      setSaved(true);
      void queryClient.invalidateQueries({ queryKey: journalKeyRoot });
    } catch (e) {
      const err = toAppError(e);
      setError(err.details?.outcomeNote ?? err.message);
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="flex flex-col gap-2">
      <Field label={JOURNAL_COPY.whatNext} id={`${id}-next`} error={error ?? undefined}>
        <textarea
          rows={3}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setSaved(false);
          }}
          className={TEXTAREA}
        />
      </Field>
      <div className="flex items-center gap-3">
        <Button variant="secondary" size="sm" disabled={saving} onClick={() => void save()}>
          {JOURNAL_COPY.save}
        </Button>
        {saved && (
          <span role="status" className="text-[13px] text-text-2">
            {JOURNAL_COPY.saved}
          </span>
        )}
      </div>
    </div>
  );
}

function AddNoteCard({ money, onDone }: { money: Money; onDone: (saved: boolean) => void }) {
  const id = useId();
  const queryClient = useQueryClient();
  const [note, setNote] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  async function save() {
    setError(null);
    setSaving(true);
    try {
      await journalAdd({ money, note });
      void queryClient.invalidateQueries({ queryKey: journalKeyRoot });
      onDone(true);
    } catch (e) {
      const err = toAppError(e);
      setError(err.details?.note ?? err.message);
    } finally {
      setSaving(false);
    }
  }

  return (
    <Card title={JOURNAL_COPY.addNote}>
      <div className="flex flex-col gap-3">
        <Field label={JOURNAL_COPY.noteField} id={`${id}-note`} error={error ?? undefined}>
          <textarea
            rows={4}
            value={note}
            onChange={(e) => setNote(e.target.value)}
            className={TEXTAREA}
          />
        </Field>
        <div className="flex gap-3">
          <Button variant="primary" disabled={saving} onClick={() => void save()}>
            {JOURNAL_COPY.save}
          </Button>
          <Button variant="ghost" onClick={() => onDone(false)}>
            {JOURNAL_COPY.cancel}
          </Button>
        </div>
      </div>
    </Card>
  );
}
