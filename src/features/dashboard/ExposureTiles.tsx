// Portfolio exposure tiles (UI_SPEC §5.3, task P8-06). The maths is Decimal in Rust
// (`compute_exposure`); this only formats the strings it returns.

import { useQuery } from "@tanstack/react-query";
import { ErrorState, Skeleton, Tile } from "../../components";
import { fmtMoney } from "../../lib/format";
import { computeExposure } from "../../lib/ipc";
import { toAppError, type Position } from "../../lib/types";

export const EXPOSURE_COPY = {
  title: "Exposure",
  gross: { label: "Gross exposure", sub: "Long + short" },
  net: { label: "Net exposure", sub: "Long − short" },
  long: { label: "Long exposure", sub: "Market value of long positions" },
  short: { label: "Short exposure", sub: "Market value of short positions" },
} as const;

const GRID = "grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4";

function ExposureSkeleton() {
  return (
    <div className={GRID} data-testid="exposure-loading">
      {[0, 1, 2, 3].map((i) => (
        <div key={i} className="flex flex-col gap-3 rounded-md border border-line bg-s1 p-4">
          <Skeleton w={96} h={11} />
          <Skeleton w="70%" h={24} />
          <Skeleton w={80} h={12} />
        </div>
      ))}
    </div>
  );
}

export type ExposureTilesProps = {
  accountId: number | undefined;
  /** The positions query's data (undefined while loading or on error). */
  positions: Position[] | undefined;
  /** `dataUpdatedAt` of the positions query: recompute on every refresh. */
  positionsUpdatedAt: number;
  /** The positions query failed (its card shows the error; these tiles hide). */
  positionsError: boolean;
};

export function ExposureTiles({
  accountId,
  positions,
  positionsUpdatedAt,
  positionsError,
}: ExposureTilesProps) {
  const exposure = useQuery({
    queryKey: ["exposure", accountId, positionsUpdatedAt],
    queryFn: () => computeExposure(positions ?? []),
    enabled: accountId !== undefined && positions !== undefined,
    // Keep showing the last figures while a refresh recomputes, but never another account's.
    placeholderData: (prev, prevQuery) =>
      prevQuery?.queryKey[1] === accountId ? prev : undefined,
    gcTime: 60_000,
  });

  // The Positions card shows a positions error; nothing to compute without them.
  if (positionsError && !exposure.data) return null;

  return (
    <section aria-labelledby="exposure-title" className="flex flex-col gap-3">
      <h2 id="exposure-title" className="text-[15px] font-semibold text-text">
        {EXPOSURE_COPY.title}
      </h2>
      {exposure.isError && !exposure.data ? (
        <ErrorState error={toAppError(exposure.error)} onRetry={() => void exposure.refetch()} />
      ) : !exposure.data ? (
        <ExposureSkeleton />
      ) : (
        <div className={GRID}>
          <Tile
            label={EXPOSURE_COPY.gross.label}
            value={fmtMoney(exposure.data.gross)}
            sub={EXPOSURE_COPY.gross.sub}
          />
          <Tile
            label={EXPOSURE_COPY.net.label}
            value={fmtMoney(exposure.data.net)}
            sub={EXPOSURE_COPY.net.sub}
          />
          <Tile
            label={EXPOSURE_COPY.long.label}
            value={fmtMoney(exposure.data.long)}
            sub={EXPOSURE_COPY.long.sub}
          />
          <Tile
            label={EXPOSURE_COPY.short.label}
            value={fmtMoney(exposure.data.short)}
            sub={EXPOSURE_COPY.short.sub}
          />
        </div>
      )}
    </section>
  );
}
