// Which screen the user is on, sent with each question (IPC.md `CoachScreenContext`; the
// consent text says so). Ids only: no amounts, no draft orders.
import type { QueryClient } from "@tanstack/react-query";
import type { CoachScreenContext, Instrument } from "../../lib/types";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

const SCREENS = new Map<string, CoachScreenContext["screen"]>(
  (
    [
      "today",
      "discover",
      "holdings",
      "instrument",
      "trade",
      "journal",
      "learn",
      "practice",
    ] as const
  ).map((s) => [s, s]),
);

function decode(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

/** The screen and the id in the path (as typed: an instrument id may be a ticker). */
export function parseScreen(pathname: string): {
  screen: CoachScreenContext["screen"];
  id: string | undefined;
} {
  const [, first = "", second = ""] = pathname.split("/");
  const screen = SCREENS.get(first) ?? "other";
  return { screen, id: second === "" ? undefined : decode(second) };
}

/** The context for a question asked now. Reads what the page has loaded; never fetches. */
export function coachContext(queryClient: QueryClient, pathname: string): CoachScreenContext {
  const { screen, id } = parseScreen(pathname);
  if (id === undefined) return { screen };
  if (screen === "learn") return { screen, lessonId: id };
  if (screen !== "instrument" && screen !== "trade") return { screen };
  // Same key as `instrumentKey` (InstrumentPage, TradePage).
  const loaded = queryClient.getQueryData<Instrument>(["instrument", id])?.id;
  const instrumentId = loaded ?? (UUID.test(id) ? id : undefined);
  return instrumentId ? { screen, instrumentId } : { screen };
}
