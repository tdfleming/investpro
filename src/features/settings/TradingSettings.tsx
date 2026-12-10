// Settings → Trading (UI_SPEC §5.10, task P8-03): row density, default order type and
// default time in force, saved with `update_settings`. The order ticket starts new orders
// with the defaults (Ticket.tsx `ticketDefaults`) and every DataTable reads the density
// (DensityContext, provided by the shell). Defaults only pre-fill the ticket; Rust still
// validates every draft.
import { useId } from "react";
import { Field, Segmented, Select, Skeleton } from "../../components";
import { useSettings, useUpdateSettings } from "../../lib/settings";
import { toAppError, type Settings } from "../../lib/types";
import { ORDER_TYPES, TIFS } from "../orders/ticketOptions";

export const TRADING_CARD_TITLE = "Trading";
export const DENSITY_LABEL = "Row density";
export const ORDER_TYPE_LABEL = "Default order type";
export const TIF_LABEL = "Default time in force";
export const DENSITY_HINT = "Comfortable makes every table's rows taller.";
export const DEFAULTS_HINT =
  "New order tickets start with these. Every order is still checked before it can be previewed.";

const DENSITIES: readonly { value: Settings["density"]; label: string }[] = [
  { value: "compact", label: "Compact" },
  { value: "comfortable", label: "Comfortable" },
];

export function TradingSettings() {
  const uid = useId();
  const settings = useSettings();
  const update = useUpdateSettings();

  if (!settings.data) {
    return settings.isError ? (
      <p role="alert" className="text-[13px] text-loss-text">
        {toAppError(settings.error).message}
      </p>
    ) : (
      <Skeleton w="100%" h={48} />
    );
  }
  const s = settings.data;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col gap-1.5">
        <span id={`${uid}-density`} className="text-[12px] font-semibold text-muted">
          {DENSITY_LABEL}
        </span>
        <Segmented
          ariaLabel={DENSITY_LABEL}
          size="md"
          options={DENSITIES.map((d) => ({ ...d, disabled: update.isPending }))}
          value={s.density}
          onChange={(density) => {
            if (density !== s.density) update.mutate({ density });
          }}
        />
        <p className="text-[12px] text-muted">{DENSITY_HINT}</p>
      </div>
      <div className="grid grid-cols-2 gap-4">
        <Field label={ORDER_TYPE_LABEL} id={`${uid}-type`}>
          <Select
            options={ORDER_TYPES}
            value={s.defaultOrderType}
            disabled={update.isPending}
            aria-describedby={`${uid}-defaults-hint`}
            onChange={(e) => {
              const defaultOrderType = ORDER_TYPES.find((o) => o.value === e.target.value)?.value;
              if (defaultOrderType) update.mutate({ defaultOrderType });
            }}
          />
        </Field>
        <Field label={TIF_LABEL} id={`${uid}-tif`}>
          <Select
            options={TIFS}
            value={s.defaultTif}
            disabled={update.isPending}
            aria-describedby={`${uid}-defaults-hint`}
            onChange={(e) => {
              const defaultTif = TIFS.find((t) => t.value === e.target.value)?.value;
              if (defaultTif) update.mutate({ defaultTif });
            }}
          />
        </Field>
      </div>
      <p id={`${uid}-defaults-hint`} className="-mt-2 text-[12px] text-muted">
        {DEFAULTS_HINT}
      </p>
      {update.isError && (
        <p role="alert" className="text-[13px] text-loss-text">
          {toAppError(update.error).message}
        </p>
      )}
    </div>
  );
}
