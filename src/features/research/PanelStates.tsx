import { Button, Skeleton } from "../../components";

/** Loading state for a research panel: skeleton rows in `--s2` (UI_SPEC §5). */
export function PanelSkeleton({ label, rows = 6 }: { label: string; rows?: number }) {
  return (
    <div className="flex flex-col gap-3" aria-busy="true" aria-label={label}>
      {Array.from({ length: rows }, (_, i) => (
        <Skeleton key={i} w="100%" h={20} />
      ))}
    </div>
  );
}

/** "Load more"-style paging button; shows "Loading…" while the next page loads. */
export function LoadMore({
  label,
  loading,
  onClick,
}: {
  label: string;
  loading: boolean;
  onClick: () => void;
}) {
  return (
    <div className="flex justify-center p-3">
      <Button size="sm" onClick={onClick} disabled={loading}>
        {loading ? "Loading…" : label}
      </Button>
    </div>
  );
}
