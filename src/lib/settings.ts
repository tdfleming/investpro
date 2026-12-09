// User settings (IPC.md § `commands/app.rs`: `get_settings` / `update_settings`).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { getSettings, updateSettings } from "./ipc";
import type { SettingsPatch } from "./types";

export const settingsKey = ["settings"] as const;

export function useSettings(enabled = true) {
  return useQuery({ queryKey: settingsKey, queryFn: getSettings, enabled, staleTime: Infinity });
}

/** Saves a settings patch; the returned settings replace the cached copy. */
export function useUpdateSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (patch: SettingsPatch) => updateSettings(patch),
    onSuccess: (settings) => queryClient.setQueryData(settingsKey, settings),
  });
}
