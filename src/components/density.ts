// Row density from Settings → Trading (UI_SPEC §5.10, task P8-03). The shell provides the
// user's choice; every DataTable reads it.
import { createContext } from "react";

export type DataTableDensity = "compact" | "comfortable";

/** The user's row density. Outside the shell (tests, gallery) it is "compact". */
export const DensityContext = createContext<DataTableDensity>("compact");

/**
 * The density a table uses: comfortable if the user chose it or the table needs it (rows
 * with action buttons are always 44 px, UI_SPEC §3); otherwise compact.
 */
export function effectiveDensity(
  user: DataTableDensity,
  requested: DataTableDensity | undefined,
): DataTableDensity {
  return user === "comfortable" || requested === "comfortable" ? "comfortable" : "compact";
}
