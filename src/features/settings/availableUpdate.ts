// The update the quiet launch check found (task P8-04; prod build only). Rust remembers it
// (`get_available_update`) and announces it once (`update-available`); both land in one
// query cache entry that the status-bar notice and Settings → Updates read. Nothing here
// downloads or installs: installing stays behind the guard in Settings → Updates.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTauriEvent } from "../../lib/events";
import { getAvailableUpdate, type UpdateCheck } from "../../lib/ipc";

export const availableUpdateKey = ["update", "available"] as const;

/** The offered update, or null. Read-only; never triggers a network check. */
export function useAvailableUpdate() {
  return useQuery({
    queryKey: availableUpdateKey,
    queryFn: getAvailableUpdate,
    staleTime: Infinity,
    retry: false,
  });
}

/** Mount once (in the shell): keeps the cache entry in step with `update-available`. */
export function useUpdateAvailableEvent(): void {
  const queryClient = useQueryClient();
  useTauriEvent("update-available", (offer) => {
    queryClient.setQueryData<UpdateCheck | null>(
      availableUpdateKey,
      offer.available ? offer : null,
    );
  });
}
