import { create } from "zustand";
import type { BuildInfo } from "../../lib/ipc";
import type { AppError, SessionState } from "../../lib/types";

type SessionStore = {
  session: SessionState | null;
  sessionError: AppError | null;
  buildInfo: BuildInfo | null;
  setSession: (session: SessionState | null) => void;
  setSessionError: (error: AppError | null) => void;
  setBuildInfo: (info: BuildInfo | null) => void;
  reset: () => void;
};

export const useSessionStore = create<SessionStore>((set) => ({
  session: null,
  sessionError: null,
  buildInfo: null,
  setSession: (session) => set({ session, sessionError: null }),
  setSessionError: (sessionError) => set({ sessionError }),
  setBuildInfo: (buildInfo) => set({ buildInfo }),
  reset: () => set({ session: null, sessionError: null, buildInfo: null }),
}));
