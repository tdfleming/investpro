import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useTauriEvent, type MarketStatusEvent } from "../../lib/events";
import { getMarketStatus } from "../../lib/ipc";
import type { MarketHoursDetail } from "../../lib/types";
import { useSessionStore } from "./sessionStore";

const ET_TIME_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});

const ET_DAY_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  weekday: "short",
});

function formatEtTime(iso: string): string | null {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  const parts = ET_TIME_FMT.formatToParts(d);
  const rawHour = parts.find((p) => p.type === "hour")?.value ?? "00";
  const hour = rawHour === "24" ? "00" : rawHour;
  const minute = parts.find((p) => p.type === "minute")?.value ?? "00";
  return `${hour}:${minute} ET`;
}

function formatEtDayTime(iso: string): string | null {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return null;
  const day = ET_DAY_FMT.format(d);
  const time = formatEtTime(iso);
  return time ? `${day} ${time}` : null;
}

/** Converts an initial `get_market_status` detail into the `MarketStatusEvent` shape. */
export function detailToStatusEvent(detail: MarketHoursDetail): MarketStatusEvent {
  const rawSession = detail.status.current_session ?? null;
  const session = rawSession && rawSession !== "other" ? rawSession : null;
  const today = detail.today_sessions;

  let nextChange: string | undefined;
  if (detail.status.is_open) {
    if (session === "regular") {
      nextChange = today.regular?.close;
    } else if (session === "pre_market") {
      nextChange = today.pre_market?.close ?? today.regular?.open;
    } else if (session === "after_hours") {
      nextChange = today.after_hours?.close;
    } else if (session === "overnight") {
      nextChange = today.overnight?.close ?? today.pre_market?.open;
    }
  } else {
    const todayOpen = today.regular?.open;
    if (todayOpen && new Date(todayOpen).getTime() > new Date(detail.current_time).getTime()) {
      nextChange = todayOpen;
    } else {
      nextChange = detail.next_sessions.regular?.open;
    }
  }

  return {
    at: detail.current_time,
    isOpen: detail.status.is_open,
    session,
    nextChange,
  };
}

export type MarketStatusDisplay = {
  dotClass: string;
  label: string;
  textClass: string;
};

/** Maps a `MarketStatusEvent` to the four UI_SPEC §4 top-bar states. */
export function formatMarketStatus(status: MarketStatusEvent | null): MarketStatusDisplay {
  if (!status) {
    return {
      dotClass: "border border-muted",
      label: "Market status",
      textClass: "text-muted",
    };
  }

  if (status.isOpen && status.session === "regular") {
    const closes = status.nextChange ? formatEtTime(status.nextChange) : null;
    return {
      dotClass: "bg-gain",
      label: closes ? `Market open · closes ${closes}` : "Market open",
      textClass: "text-text-2",
    };
  }

  if (status.isOpen && status.session === "pre_market") {
    return {
      dotClass: "bg-live",
      label: "Pre-market",
      textClass: "text-live-text",
    };
  }

  if (status.isOpen && (status.session === "after_hours" || status.session === "overnight")) {
    return {
      dotClass: "bg-live",
      label: status.session === "overnight" ? "Overnight" : "After hours",
      textClass: "text-live-text",
    };
  }

  const opens = status.nextChange ? formatEtDayTime(status.nextChange) : null;
  return {
    dotClass: "border border-muted",
    label: opens ? `Market closed · opens ${opens}` : "Market closed",
    textClass: "text-muted",
  };
}

export function MarketStatus() {
  const session = useSessionStore((s) => s.session);
  const [liveStatus, setLiveStatus] = useState<MarketStatusEvent | null>(null);

  useTauriEvent("market-status", (payload) => {
    setLiveStatus(payload);
  });

  const query = useQuery({
    queryKey: ["market-status"],
    queryFn: getMarketStatus,
    enabled: session?.state === "connected",
  });

  const effective = liveStatus ?? (query.data ? detailToStatusEvent(query.data) : null);
  const display = formatMarketStatus(effective);

  return (
    <div className={`flex items-center gap-1.5 px-2 text-[12px] ${display.textClass}`}>
      <span
        aria-hidden="true"
        className={`inline-block h-2 w-2 shrink-0 rounded-pill ${display.dotClass}`}
      />
      <span className="whitespace-nowrap">{display.label}</span>
    </div>
  );
}
