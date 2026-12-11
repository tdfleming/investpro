// The analysts' average target on the Guided company page (docs/UI_SPEC.md §10.5): the
// only price target there, always with its source. The coach never gives one of its own.
import { useAnalysts } from "../../research/queries";
import { money } from "../../research/researchFormat";
import { fmtCalendarDate } from "../../today/copy";

export const analystTargetText = (price: string, date: string) =>
  `Analysts' average target: ${price} (from ClearStreet analyst data, ${date})`;

/** Nothing while loading, without a target, or when the read fails: it is an extra. */
export function AnalystTarget({ instrumentId }: { instrumentId: string }) {
  const consensus = useAnalysts(instrumentId).data;
  if (!consensus?.price_target) return null;
  const { average, currency } = consensus.price_target;
  return (
    <p data-testid="analyst-target" className="text-[13px] text-muted">
      {analystTargetText(money(average, currency), fmtCalendarDate(consensus.date))}
    </p>
  );
}
