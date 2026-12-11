// UI_SPEC §10.6 step 5 (and the journal's "facts shown at the time", §10.8): Rust's
// pre-trade facts as rows with an icon by level. The icon carries the level for screen
// readers ("Fits", "Heads up", "Blocks"; invented, N3-05) so colour is never the only cue.
import { BlockIcon, CheckIcon } from "../../components/icons";
import { AlertTriangleIcon } from "../../components/icons";
import type { PretradeFact } from "../../lib/types";
import { factText } from "./copy";

const LEVEL = {
  ok: { Icon: CheckIcon, cls: "text-gain", label: "Fits" },
  warn: { Icon: AlertTriangleIcon, cls: "text-live", label: "Heads up" },
  block: { Icon: BlockIcon, cls: "text-loss", label: "Blocks" },
} as const;

export function FactList({
  facts,
  name,
  label,
}: {
  facts: readonly PretradeFact[];
  /** "Apple Inc. (AAPL)", placed into the sentences. */
  name: string;
  label?: string;
}) {
  return (
    <ul aria-label={label} className="flex flex-col gap-2" data-testid="fact-list">
      {facts.map((f, i) => {
        const { Icon, cls, label: levelLabel } = LEVEL[f.level];
        return (
          <li key={`${f.kind}-${i}`} data-level={f.level} className="flex items-start gap-2.5">
            <Icon size={16} title={levelLabel} className={`mt-0.5 shrink-0 ${cls}`} />
            <span className="text-[14px] leading-5 text-text">{factText(f, name)}</span>
          </li>
        );
      })}
    </ul>
  );
}
