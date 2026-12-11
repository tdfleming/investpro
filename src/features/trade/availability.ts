import type { Instrument } from "../../lib/types";
import { isOtcVenue, looksLikeOsi } from "../orders/schema";
import { TRADE_COPY } from "./copy";

/**
 * "Not available in Guided mode" for options (and OSI-shaped symbols), OTC stocks and
 * anything not a stock/fund (SAFETY.md N-1 / N-4; Rust refuses them anyway). `null` when
 * Guided mode can trade it.
 */
export function guidedUnavailable(inst: Instrument): string | null {
  const type = inst.instrument_type;
  if (type === "OPTION" || looksLikeOsi(inst.symbol) || isOtcVenue(inst.venue)) {
    return TRADE_COPY.notAvailable;
  }
  if (type !== undefined && type !== null && type !== "COMMON_STOCK") {
    return TRADE_COPY.notAvailable;
  }
  return null;
}
