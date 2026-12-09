// Settings (`/settings`, docs/UI_SPEC.md §5.10). Notifications (P5) and Omni exist so far
// (task P4-01); the other sections arrive with their phases.

import { Card } from "../../components";
import { OmniAccessSetting } from "../omni/Consent";
import { NotificationSettings } from "./NotificationSettings";

export function SettingsPage() {
  return (
    <section aria-labelledby="settings-title" className="flex max-w-[720px] flex-col gap-4">
      <h1 id="settings-title" className="text-[22px] font-bold text-text">
        Settings
      </h1>
      <Card title="Notifications">
        <NotificationSettings />
      </Card>
      <Card title="Omni">
        <OmniAccessSetting />
      </Card>
      <p className="text-[13px] text-muted">More settings arrive in a later phase.</p>
    </section>
  );
}
