// TanStack Query wiring for option instructions (IPC.md `list_option_instructions`).
import { useQuery } from "@tanstack/react-query";
import { listOptionInstructions } from "../../lib/ipc";

/** Account-scoped, so switching accounts never shows another account's instructions. */
export const instructionsKey = (accountId: number | undefined) =>
  ["optionInstructions", accountId] as const;

/** ClearStreet's list merged with local REJECTED / UNKNOWN rows. Read-only. */
export function useInstructions(accountId: number | undefined) {
  return useQuery({
    queryKey: instructionsKey(accountId),
    queryFn: listOptionInstructions,
    enabled: accountId !== undefined,
  });
}
