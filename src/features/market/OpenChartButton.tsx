import { useMutation } from "@tanstack/react-query";
import { Button } from "../../components";
import { openChartWindow } from "../../lib/ipc";
import { toAppError, type Instrument } from "../../lib/types";

/**
 * UI_SPEC §5.5 "Open chart": opens the isolated chart window (§5.9) for the instrument.
 * The symbol is passed exactly (OSI symbols keep their spaces); Rust maps the exchange
 * and, for an option, opens the underlying instead.
 */
export function OpenChartButton({ inst }: { inst: Instrument }) {
  const open = useMutation({
    mutationFn: () => openChartWindow(inst.symbol, inst.venue),
  });
  return (
    <>
      <Button onClick={() => open.mutate()} disabled={open.isPending}>
        Open chart
      </Button>
      {open.isError && (
        <span role="alert" className="self-center text-[13px] text-loss-text">
          {toAppError(open.error).message}
        </span>
      )}
    </>
  );
}
