// Settings (`/settings`, docs/UI_SPEC.md §5.10): Safety (P7-03), Account, Trading, Polling
// (P8-03), Notifications (P5), Omni (P4-01), Updates (P7-01, P8-04) and About (P8-03).

import { useEffect } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useLocation } from "react-router-dom";
import { Card } from "../../components";
import type { UpdateCheck } from "../../lib/ipc";
import { OmniAccessSetting } from "../omni/Consent";
import { SETTINGS_CARD_TITLE } from "../onboarding/safetyTourCopy";
import { SafetyTourSetting } from "../onboarding/SafetyTourSetting";
import { ABOUT_CARD_TITLE, AboutSettings } from "./AboutSettings";
import { ACCOUNT_CARD_TITLE, AccountSettings } from "./AccountSettings";
import { availableUpdateKey, useAvailableUpdate } from "./availableUpdate";
import { NotificationSettings } from "./NotificationSettings";
import { POLLING_CARD_TITLE, PollingSettings } from "./PollingSettings";
import { TRADING_CARD_TITLE, TradingSettings } from "./TradingSettings";
import { UPDATES_ANCHOR } from "./UpdateNotice";
import { UPDATES_CARD_TITLE, UpdateSettings } from "./UpdateSettings";

export function SettingsPage() {
  const location = useLocation();
  const queryClient = useQueryClient();
  const offered = useAvailableUpdate().data;

  // The status-bar "Update available" notice links to /settings#updates.
  useEffect(() => {
    if (location.hash !== `#${UPDATES_ANCHOR}`) return;
    const card = document.getElementById(UPDATES_ANCHOR);
    card?.scrollIntoView?.({ block: "start" });
    card?.focus();
  }, [location.hash, location.key]);

  return (
    <section aria-labelledby="settings-title" className="flex max-w-[720px] flex-col gap-4">
      <h1 id="settings-title" className="text-[22px] font-bold text-text">
        Settings
      </h1>
      <Card title={SETTINGS_CARD_TITLE}>
        <SafetyTourSetting />
      </Card>
      <Card title={ACCOUNT_CARD_TITLE}>
        <AccountSettings />
      </Card>
      <Card title={TRADING_CARD_TITLE}>
        <TradingSettings />
      </Card>
      <Card title={POLLING_CARD_TITLE}>
        <PollingSettings />
      </Card>
      <Card title="Notifications">
        <NotificationSettings />
      </Card>
      <Card title="Omni">
        <OmniAccessSetting />
      </Card>
      <Card title={UPDATES_CARD_TITLE} id={UPDATES_ANCHOR} tabIndex={-1}>
        <UpdateSettings
          offered={offered}
          onChecked={(result) =>
            queryClient.setQueryData<UpdateCheck | null>(
              availableUpdateKey,
              result.available ? result : null,
            )
          }
        />
      </Card>
      <Card title={ABOUT_CARD_TITLE}>
        <AboutSettings />
      </Card>
    </section>
  );
}
