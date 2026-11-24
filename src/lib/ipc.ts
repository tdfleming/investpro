// Typed wrappers for every Tauri command (docs/IPC.md). Components never call invoke()
// directly; they import from here.
import { invoke } from "@tauri-apps/api/core";

export type BuildInfo = {
  version: string;
  build: "mock" | "prod";
  /** ClearStreet host this build talks to, e.g. "localhost:4011". */
  host: string;
};

export const getBuildInfo = () => invoke<BuildInfo>("get_build_info");
