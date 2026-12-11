// The filters in plain words, with "Change filters" to take some out (docs/UI_SPEC.md §10.4).
// Nothing runs until "Run search".
import { useRef, useState } from "react";
import { Button } from "../../components";
import { DISCOVER_COPY } from "./copy";
import type { PlainFilter } from "./ideas";

export function FilterEditor({
  filters,
  alreadyRun = false,
  onRun,
}: {
  filters: readonly PlainFilter[];
  /** These filters' results are on screen: "Run search" shows only after a change. */
  alreadyRun?: boolean;
  onRun: (filters: PlainFilter[]) => void;
}) {
  const [kept, setKept] = useState<readonly PlainFilter[]>(filters);
  const [editing, setEditing] = useState(false);
  const listRef = useRef<HTMLUListElement>(null);
  const changed = kept.length !== filters.length;
  return (
    <div className="flex flex-col gap-3">
      <ul
        ref={listRef}
        tabIndex={-1}
        aria-label={DISCOVER_COPY.filters}
        className="flex flex-col gap-1.5 text-[14px] text-text outline-none"
      >
        {kept.map((f, i) => (
          <li key={i} className="flex items-center gap-3">
            <span>{f.line}</span>
            {editing && (
              <Button
                size="sm"
                variant="ghost"
                aria-label={DISCOVER_COPY.removeFilter(f.line)}
                onClick={() => {
                  setKept(kept.filter((x) => x !== f));
                  // The pressed button is gone.
                  listRef.current?.focus();
                }}
              >
                {DISCOVER_COPY.remove}
              </Button>
            )}
          </li>
        ))}
      </ul>
      {kept.length === 0 && (
        <p role="status" className="text-[13px] text-muted">
          {DISCOVER_COPY.noFilters}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        {(!alreadyRun || changed) && (
          <Button variant="primary" disabled={kept.length === 0} onClick={() => onRun([...kept])}>
            {DISCOVER_COPY.run}
          </Button>
        )}
        {!editing && kept.length > 0 && (
          <Button
            onClick={() => {
              setEditing(true);
              listRef.current?.focus();
            }}
          >
            {DISCOVER_COPY.change}
          </Button>
        )}
      </div>
    </div>
  );
}
