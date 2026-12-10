// Today: health card (UI_SPEC §10.3 item 1). Rules-based plan health from Rust; no AI.
import { useNavigate } from "react-router-dom";
import { Button, Card, ErrorState, LastUpdated, Skeleton, Term } from "../../components";
import { compareDecimal } from "../../lib/decimal";
import type { AppError, PlanHealth, TargetMix } from "../../lib/types";
import { figurePct, HEALTH_TITLES, MIX_LABELS, TODAY_COPY } from "./copy";
import { PLAN_HEALTH_REFRESH_MS } from "./queries";

type Mix = { corePct: string; companiesPct: string; cashPct: string };

const SEGMENTS = [
  { key: "corePct", swatch: "bg-accent" },
  { key: "companiesPct", swatch: "bg-accent-text" },
  { key: "cashPct", swatch: "bg-muted" },
] as const;

/** A percent string clamped to 0–100 for a CSS width (never parsed to a number). */
function widthPct(value: string): string {
  if (compareDecimal(value, "0") !== 1) return "0";
  if (compareDecimal(value, "100") === 1) return "100";
  return value.trim();
}

function mixText(mix: Mix): string {
  return SEGMENTS.map((s) => `${MIX_LABELS[s.key]} ${figurePct(mix[s.key])}%`).join(", ");
}

function MixRow({ label, mix }: { label: string; mix: Mix }) {
  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex flex-wrap items-baseline justify-between gap-2 text-[13px]">
        <span className="font-semibold text-text-2">{label}</span>
        <span className="font-num text-text-2 tabular-nums">
          {SEGMENTS.map((s, i) => (
            <span key={s.key}>
              {i > 0 && " · "}
              {MIX_LABELS[s.key]} {figurePct(mix[s.key])}%
            </span>
          ))}
        </span>
      </div>
      <div
        role="img"
        aria-label={`${label}: ${mixText(mix)}`}
        className="flex h-3 w-full overflow-hidden rounded-pill bg-s3"
      >
        {SEGMENTS.map((s) => (
          <span
            key={s.key}
            data-segment={s.key}
            className={`${s.swatch} h-full`}
            style={{ width: `${widthPct(mix[s.key])}%` }}
          />
        ))}
      </div>
    </div>
  );
}

/** Current vs target, three labelled segments (never colour alone). */
export function MixBar({ now, target }: { now: Mix; target: TargetMix | null }) {
  return (
    <div className="flex flex-col gap-3" data-testid="mix-bar">
      <h3 className="text-[13px] font-semibold text-text">{TODAY_COPY.health.mixTitle}</h3>
      <MixRow label={TODAY_COPY.health.mixNow} mix={now} />
      {target && <MixRow label={TODAY_COPY.health.mixPlan} mix={target} />}
      <ul className="flex flex-wrap gap-4 text-[12px] text-muted">
        {SEGMENTS.map((s) => (
          <li key={s.key} className="flex items-center gap-1.5">
            <span aria-hidden="true" className={`inline-block size-2.5 rounded-pill ${s.swatch}`} />
            {s.key === "corePct" ? (
              <Term termId="index-fund">{MIX_LABELS[s.key]}</Term>
            ) : (
              MIX_LABELS[s.key]
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}

export type HealthCardProps = {
  health: PlanHealth | undefined;
  isPending: boolean;
  error: AppError | null;
  onRetry: () => void;
  /** The accepted plan's target mix, when there is one. */
  target: TargetMix | null;
  /** The reason sentences, already phrased (most important first). */
  sentences: readonly string[];
};

export function HealthCard({
  health,
  isPending,
  error,
  onRetry,
  target,
  sentences,
}: HealthCardProps) {
  const navigate = useNavigate();
  return (
    <Card
      title={TODAY_COPY.health.cardTitle}
      actions={
        health ? (
          <LastUpdated
            at={health.at}
            intervalMs={PLAN_HEALTH_REFRESH_MS}
            label={TODAY_COPY.health.checked}
          />
        ) : undefined
      }
    >
      {health ? (
        <div className="flex flex-col gap-4">
          <div className="flex flex-col gap-2">
            <p className="text-[18px] font-semibold text-text" data-testid="health-title">
              {HEALTH_TITLES[health.status]}
            </p>
            {sentences.length > 0 && (
              <ul className="flex list-disc flex-col gap-1 pl-5 text-[14px] text-text-2">
                {sentences.slice(0, 3).map((s, i) => (
                  <li key={i}>{s}</li>
                ))}
              </ul>
            )}
            {health.status === "no_plan" && (
              <div>
                <Button size="sm" onClick={() => navigate("/plan")}>
                  {TODAY_COPY.health.makePlan}
                </Button>
              </div>
            )}
          </div>
          {health.mix && <MixBar now={health.mix} target={target} />}
          {/* Refetch failed: keep the last check on screen, flag it, offer Retry. */}
          {error && <ErrorState error={error} onRetry={onRetry} />}
        </div>
      ) : isPending ? (
        <div className="flex flex-col gap-3" data-testid="health-loading">
          <Skeleton w="45%" h={22} />
          <Skeleton w="85%" h={14} />
          <Skeleton w="70%" h={14} />
          <Skeleton w="100%" h={12} />
        </div>
      ) : error ? (
        <ErrorState error={error} onRetry={onRetry} />
      ) : null}
    </Card>
  );
}
