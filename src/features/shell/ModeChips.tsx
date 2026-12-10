// Top-bar mode chip and REAL MONEY chip (UI_SPEC §10.1). Both render nothing until Rust has
// reported the mode, so the top bar stays as in 0.1.2 when the mode is unknown.
import { useNavigate } from "react-router-dom";
import { MODE_ANCHOR } from "../settings/ModeCard";
import { useModeStore } from "./modeStore";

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
