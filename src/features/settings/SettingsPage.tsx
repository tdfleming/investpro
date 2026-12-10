// Settings (`/settings`, docs/UI_SPEC.md §5.10). Safety (P7-03), Notifications (P5), Omni
// (task P4-01) and Updates (P7-01) exist so far; the other sections arrive with their phases.

import { Card } from "../../components";
import { OmniAccessSetting } from "../omni/Consent";
import { SETTINGS_CARD_TITLE } from "../onboarding/safetyTourCopy";
import { SafetyTourSetting } from "../onboarding/SafetyTourSetting";
import { NotificationSettings } from "./NotificationSettings";
import { UPDATES_CARD_TITLE, UpdateSettings } from "./UpdateSettings";

export function SettingsPage() {
  return (
    <section aria-labelledby="settings-title" className="flex max-w-[720px] flex-col gap-4">
      <h1 id="settings-title" className="text-[22px] font-bold text-text">
        Settings
      </h1>
      <Card title={SETTINGS_CARD_TITLE}>
        <SafetyTourSetting />
      </Card>
      <Card title="Notifications">
        <NotificationSettings />
      </Card>
      <Card title="Omni">
        <OmniAccessSetting />
      </Card>
      <Card title={UPDATES_CARD_TITLE}>
        <UpdateSettings />
      </Card>
      <p className="text-[13px] text-muted">More settings arrive in a later phase.</p>
    </section>
  );
}
