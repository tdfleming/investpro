// Settings (`/settings`, docs/UI_SPEC.md §5.10): Safety (P7-03), Account, Trading, Polling
// (P8-03), Notifications (P5), Omni (P4-01), Updates (P7-01, P8-04) and About (P8-03).
// Mode (N1-07, UI_SPEC §10.11): the first card in Guided mode, the last in Pro mode; hidden
// until Rust has reported the mode.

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
import { useModeStore } from "../shell/modeStore";
import { availableUpdateKey, useAvailableUpdate } from "./availableUpdate";
import { COACH_ANCHOR, COACH_CARD_TITLE, CoachCardBody } from "./CoachCard";
import { MODE_ANCHOR, MODE_CARD_TITLE, ModeCardBody } from "./ModeCard";
import { NotificationSettings } from "./NotificationSettings";
import { POLLING_CARD_TITLE, PollingSettings } from "./PollingSettings";
import { TRADING_CARD_TITLE, TradingSettings } from "./TradingSettings";
import { UPDATES_ANCHOR } from "./UpdateNotice";
import { UPDATES_CARD_TITLE, UpdateSettings } from "./UpdateSettings";

export function SettingsPage() {
  const location = useLocation();
  const queryClient = useQueryClient();
  const offered = useAvailableUpdate().data;
  const mode = useModeStore((s) => s.state?.mode);

  const modeCard = mode && (
    <Card title={MODE_CARD_TITLE} id={MODE_ANCHOR} tabIndex={-1}>
      <ModeCardBody />
    </Card>
  );

  // The status-bar "Update available" notice links to /settings#updates; the top-bar mode
  // chip to /settings#mode, the coach dock to /settings#coach.
  useEffect(() => {
    const anchor = location.hash.slice(1);
    if (![UPDATES_ANCHOR, MODE_ANCHOR, COACH_ANCHOR].includes(anchor)) return;
    const card = document.getElementById(anchor);
    card?.scrollIntoView?.({ block: "start" });
    card?.focus();
  }, [location.hash, location.key, mode]);

  return (
    <section aria-labelledby="settings-title" className="flex max-w-[720px] flex-col gap-4">
      <h1 id="settings-title" className="text-[22px] font-bold text-text">
        Settings
      </h1>
      {mode === "guided" && modeCard}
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
      {mode === "guided" && (
        <Card title={COACH_CARD_TITLE} id={COACH_ANCHOR} tabIndex={-1}>
          <CoachCardBody />
        </Card>
      )}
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
      {mode === "pro" && modeCard}
    </section>
  );
}
