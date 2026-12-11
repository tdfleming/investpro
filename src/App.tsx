import { useEffect } from "react";
import { QueryClientProvider, useQueryClient } from "@tanstack/react-query";
import { BrowserRouter, useLocation, useNavigate } from "react-router-dom";
import { clearCoachOnSessionChange } from "./features/coach/coachStore";
import { resetOmniState } from "./features/omni/queries";
import {
  homePath,
  MODE_ERROR_MESSAGE,
  retryMode,
  useMode,
  useModeStore,
  useModeSync,
} from "./features/shell/modeStore";
import { useSessionStore } from "./features/shell/sessionStore";
import { useTauriEvent } from "./lib/events";
import { getBuildInfo, getSessionState } from "./lib/ipc";
import { queryClient } from "./lib/queryClient";
import { toAppError } from "./lib/types";
import { AppRoutes } from "./routes";

const TRANSIENT_AUTH_PATHS = new Set(["/connect/passphrase", "/unlock"]);

export function SessionBootstrap() {
  const navigate = useNavigate();
  const location = useLocation();
  const session = useSessionStore((s) => s.session);
  const sessionError = useSessionStore((s) => s.sessionError);
  const setSession = useSessionStore((s) => s.setSession);
  const setSessionError = useSessionStore((s) => s.setSessionError);
  const setBuildInfo = useSessionStore((s) => s.setBuildInfo);
  const sessionQueryClient = useQueryClient();
  // Guided/Pro (N1-07): `mode_get` on launch, then every `mode-changed`.
  useModeSync();
  const modeLoading = useModeStore((s) => s.status === "loading");
  const modeError = useModeStore((s) => s.status === "error");
  const home = homePath(useMode());

  useTauriEvent("session-changed", (next) => {
    // Omni state belongs to one account and session: drop it on every session change
    // (Rust drops its polls and stored answers too).
    resetOmniState(sessionQueryClient);
    clearCoachOnSessionChange(useSessionStore.getState().session, next);
    setSession(next);
  });

  useEffect(() => {
    let active = true;
    void Promise.allSettled([getSessionState(), getBuildInfo()]).then(([sessRes, buildRes]) => {
      if (!active) return;
      if (buildRes.status === "fulfilled") {
        setBuildInfo(buildRes.value);
      }
      if (sessRes.status === "fulfilled") {
        setSession(sessRes.value);
      } else {
        setSessionError(toAppError(sessRes.reason));
      }
    });
    return () => {
      active = false;
    };
  }, [setBuildInfo, setSession, setSessionError]);

  // Dev-only routes (e.g. /dev/components) render without a session or Tauri backend.
  const devRoute = import.meta.env.DEV && location.pathname.startsWith("/dev/");

  useEffect(() => {
    if (!session || devRoute) return;
    if (session.state === "no_key" && location.pathname !== "/connect") {
      navigate("/connect", { replace: true });
    } else if (session.state === "locked" && location.pathname !== "/unlock") {
      navigate("/unlock", { replace: true });
    } else if (
      session.state === "needs_passphrase" &&
      location.pathname !== "/connect/passphrase"
    ) {
      navigate("/connect/passphrase", { replace: true });
    } else if (session.state === "connected" && TRANSIENT_AUTH_PATHS.has(location.pathname)) {
      navigate(home, { replace: true });
    }
  }, [session, location.pathname, navigate, devRoute, home]);

  if (devRoute) return <AppRoutes />;

  // Wait for the mode too, so a Guided launch never flashes the Pro screens.
  if ((!session && !sessionError) || (session && modeLoading)) {
    return (
      <main className="flex h-full items-center justify-center bg-bg text-[14px] text-muted">
        Starting InvestPro…
      </main>
    );
  }

  // `mode_get` failed: never guess Pro (fail closed). Retry reads it again.
  if (session && modeError) {
    return (
      <main className="flex h-full items-center justify-center bg-bg p-6">
        <div
          role="alert"
          className="flex max-w-[440px] flex-col items-start gap-3 rounded-lg border border-loss-line bg-loss-soft p-6 text-[14px] text-loss-text"
        >
          <p>{MODE_ERROR_MESSAGE}</p>
          <button
            type="button"
            onClick={retryMode}
            className="h-9 rounded-sm border border-line bg-s2 px-3.5 text-[13px] font-medium text-text hover:bg-s3"
          >
            Retry
          </button>
        </div>
      </main>
    );
  }

  if (!session && sessionError) {
    return (
      <main className="flex h-full items-center justify-center bg-bg p-6">
        <div
          role="alert"
          className="flex max-w-[440px] flex-col items-start gap-3 rounded-lg border border-loss-line bg-loss-soft p-6 text-[14px] text-loss-text"
        >
          <p>{sessionError.message}</p>
          {sessionError.requestId && (
            <p className="font-num text-[12px] text-muted">Request ID: {sessionError.requestId}</p>
          )}
          <button
            type="button"
            onClick={() => {
              setSessionError(null);
              void getSessionState()
                .then(setSession)
                .catch((err) => setSessionError(toAppError(err)));
            }}
            className="h-9 rounded-sm border border-line bg-s2 px-3.5 text-[13px] font-medium text-text hover:bg-s3"
          >
            Retry
          </button>
        </div>
      </main>
    );
  }

  return <AppRoutes />;
}

function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <BrowserRouter>
        <SessionBootstrap />
      </BrowserRouter>
    </QueryClientProvider>
  );
}

export default App;
