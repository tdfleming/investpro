// Friendly exchange names for display. The API gives listing and execution venues as ISO
// 10383 MICs (e.g. "XNMS"); people know them as "NASDAQ", "NYSE", …. Display only: the raw
// MIC is still what goes to commands (e.g. `open_chart_window`, which maps it in Rust).

const EXCHANGE_NAMES: Readonly<Record<string, string>> = {
  // Nasdaq: the operating MIC and its three market tiers (Global Select, Global, Capital).
  XNAS: "NASDAQ",
  XNGS: "NASDAQ",
  XNMS: "NASDAQ",
  XNCM: "NASDAQ",
  XNYS: "NYSE",
  // NYSE American (formerly the American Stock Exchange): shown as "AMEX".
  XASE: "AMEX",
  ARCX: "NYSE Arca",
  BATS: "Cboe BZX",
};

/**
 * Friendly name for an exchange MIC, e.g. "XNMS" → "NASDAQ", "XASE" → "AMEX". Matching is
 * case-insensitive; an unknown or blank code is returned exactly as given.
 */
export function exchangeName(mic: string): string {
  return EXCHANGE_NAMES[mic.trim().toUpperCase()] ?? mic;
}
