// Settings → Safety (UI_SPEC §5.10, §6.4): re-opens the safety tour. Opening it changes no
// setting and no trading state.
import { Button } from "../../components";
import { SETTINGS_BUTTON, SETTINGS_TEXT } from "./safetyTourCopy";
import { useSafetyTourStore } from "./safetyTourStore";

export function SafetyTourSetting() {
  const show = useSafetyTourStore((s) => s.show);
  return (
    <div className="flex items-center justify-between gap-4">
      <p className="text-[14px] text-text-2">{SETTINGS_TEXT}</p>
      <Button onClick={show}>{SETTINGS_BUTTON}</Button>
    </div>
  );
}
