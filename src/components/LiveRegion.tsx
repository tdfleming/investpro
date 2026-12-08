import { useAnnounceStore } from "../lib/announce";

/**
 * UI_SPEC §9: the single polite `aria-live` region. Mounted once in the Shell; fed by
 * `announce()` from src/lib/announce.ts. Visually hidden.
 */
export function LiveRegion() {
  const message = useAnnounceStore((s) => s.message);
  const seq = useAnnounceStore((s) => s.seq);
  return (
    <div role="status" aria-live="polite" aria-atomic="true" className="sr-only">
      {/* Keyed by seq so the same sentence twice is announced twice. */}
      <span key={seq}>{message}</span>
    </div>
  );
}
