// Settings → Notifications (UI_SPEC §5.10): alert notifications and tray mode (P5-03,
// P5-04). Expiry-day reminders arrive with Phase 6 (P6-05).
import { Checkbox, Skeleton } from "../../components";
import { useSettings, useUpdateSettings } from "../../lib/settings";
import { toAppError, type SettingsPatch } from "../../lib/types";

export const ALERTS_LABEL = "Show a desktop notification when an alert fires";
export const TRAY_LABEL = "Keep running in the tray when the window is closed";
export const TRAY_HINT =
  "Prices for your alerts and your positions keep updating in the background so alerts still fire. Closing the window turns live trading off. Use the tray icon to show InvestPro again or quit.";

export function NotificationSettings() {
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
  const set = (patch: SettingsPatch) => update.mutate(patch);

  return (
    <div className="flex flex-col gap-3">
      <Checkbox
        label={ALERTS_LABEL}
        checked={s.notificationsAlerts}
        disabled={update.isPending}
        onChange={(e) => set({ notificationsAlerts: e.target.checked })}
      />
      <div className="flex flex-col gap-1">
        <Checkbox
          label={TRAY_LABEL}
          checked={s.trayMode}
          disabled={update.isPending}
          aria-describedby="tray-mode-hint"
          onChange={(e) => set({ trayMode: e.target.checked })}
        />
        <p id="tray-mode-hint" className="pl-6 text-[12px] text-muted">
          {TRAY_HINT}
        </p>
      </div>
      {update.isError && (
        <p role="alert" className="text-[13px] text-loss-text">
          {toAppError(update.error).message}
        </p>
      )}
    </div>
  );
}
