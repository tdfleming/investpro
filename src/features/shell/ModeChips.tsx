// Top-bar mode chip, REAL MONEY chip and PRACTICE badge, and the practice frame around the
// content area (UI_SPEC §10.1). All render nothing special until Rust has reported the mode,
// so the top bar stays as in 0.1.2 when the mode is unknown.
import type { ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import { PracticeBadge } from "../../components";
import { cx } from "../../components/cx";
import { MODE_ANCHOR } from "../settings/ModeCard";
import { useGuidedPractice, useModeStore } from "./modeStore";

export const MODE_LABEL = { guided: "Guided", pro: "Pro" } as const;
export const REAL_MONEY_CHIP = "REAL MONEY";

export const modeChipLabel = (mode: keyof typeof MODE_LABEL) =>
  `Mode: ${MODE_LABEL[mode]}. Change mode`;

/** Ghost button "Guided" / "Pro" → Settings → Mode (both modes). */
export function ModeChip() {
  const mode = useModeStore((s) => s.state?.mode);
  const navigate = useNavigate();
  if (!mode) return null;
  return (
    <button
      type="button"
      aria-label={modeChipLabel(mode)}
      onClick={() => navigate(`/settings#${MODE_ANCHOR}`)}
      className="inline-flex h-8 shrink-0 items-center rounded-sm px-2.5 text-[12px] font-semibold text-text-2 transition-colors hover:bg-s2 hover:text-text"
    >
      {MODE_LABEL[mode]}
    </button>
  );
}

/** "REAL MONEY" pill, shown in Guided mode with real money (next to the live toggle). */
export function RealMoneyChip() {
  const show = useModeStore((s) => s.state?.mode === "guided" && s.state.money === "real");
  if (!show) return null;
  return (
    <span className="inline-flex h-6 shrink-0 items-center rounded-pill border border-line bg-s2 px-2.5 text-[11px] leading-none font-bold text-text-2">
      {REAL_MONEY_CHIP}
    </span>
  );
}

/** PRACTICE badge, shown in the top bar while money is practice (in place of the live toggle). */
export function PracticeChip() {
  const show = useGuidedPractice();
  if (!show) return null;
  return <PracticeBadge />;
}

/**
 * The content area (`<main>`). With practice money it gets a 2 px `--practice-line` top
 * border, so practice screens never look like real ones (UI_SPEC §10.1 "Practice frame").
 */
export function ContentFrame({ children }: { children: ReactNode }) {
  const practice = useGuidedPractice();
  return (
    <main
      data-practice-frame={practice ? "" : undefined}
      className={cx(
        "relative min-h-0 flex-1 overflow-auto p-6",
        practice && "border-t-2 border-practice-line",
      )}
    >
      {children}
    </main>
  );
}
