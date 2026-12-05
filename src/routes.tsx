import { lazy, Suspense } from "react";
import { useQuery } from "@tanstack/react-query";
import { Navigate, Route, Routes } from "react-router-dom";
import { ConnectPage, PassphrasePage } from "./features/connect/ConnectPage";
import { UnlockPage } from "./features/connect/UnlockPage";
import { Shell } from "./features/shell/Shell";
import { useSessionStore } from "./features/shell/sessionStore";
import { balancesKey } from "./lib/events";
import { fmtAccount, fmtMoney, fmtSignedMoney } from "./lib/format";
import { getBalances } from "./lib/ipc";
import { toAppError } from "./lib/types";

// Dev-only component gallery (task P2-00). `import.meta.env.DEV` is replaced with `false` in
// production builds, so this lazy import (and the gallery code) is dropped from the bundle.
const ComponentGallery = import.meta.env.DEV
  ? lazy(() => import("./features/dev/ComponentGallery"))
  : null;

/** Temporary Portfolio page for P0-12 (replaced by full dashboard in P1-04). */
function TempPortfolioPage() {
  const session = useSessionStore((s) => s.session);
  const accountId = session?.state === "connected" ? session.selectedAccountId : undefined;

  const query = useQuery({
    queryKey: balancesKey(accountId),
    queryFn: getBalances,
    enabled: session?.state === "connected" && accountId !== undefined,
  });

  const balances = query.data;
  const accountKind = balances ? (balances.margin_type === "NONE" ? "Cash" : "Margin") : null;
  const dailyPnlPositive = balances ? !balances.daily_pnl.trim().startsWith("-") : true;

  return (
    <section className="flex flex-col gap-6">
      <div className="flex items-baseline justify-between gap-4">
        <h1 className="text-[22px] font-bold text-text">Portfolio</h1>
        {balances && accountKind && (
          <span className="font-num text-[13px] text-muted tabular-nums">
            Account {balances.account_id} ({fmtAccount(balances.account_id)}) · {accountKind}
          </span>
        )}
      </div>

      {query.isPending ? (
        <div className="grid grid-cols-3 gap-4" aria-label="Loading balances">
          <div className="h-24 animate-pulse rounded-md border border-line bg-s2" />
          <div className="h-24 animate-pulse rounded-md border border-line bg-s2" />
          <div className="h-24 animate-pulse rounded-md border border-line bg-s2" />
        </div>
      ) : query.isError ? (
        (() => {
          const err = toAppError(query.error);
          return (
            <div
              role="alert"
              className="flex flex-col items-start gap-3 rounded-md border border-loss-line bg-loss-soft p-5 text-[14px] text-loss-text"
            >
              <p>{err.message}</p>
              {err.requestId && (
                <p className="font-num text-[12px] text-muted">Request ID: {err.requestId}</p>
              )}
              <button
                type="button"
                onClick={() => void query.refetch()}
                className="h-8 rounded-sm border border-line bg-s2 px-3 text-[13px] font-medium text-text hover:bg-s3"
              >
                Retry
              </button>
            </div>
          );
        })()
      ) : !balances ? (
        <p className="text-[14px] text-muted">No account connected.</p>
      ) : (
        <>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <div className="rounded-md border border-line bg-s1 p-5">
              <div className="text-[11px] font-semibold tracking-[0.06em] text-muted uppercase">
                Net liquidation
              </div>
              <div className="mt-2 font-num text-[24px] font-semibold text-text tabular-nums">
                {fmtMoney(balances.equity)}
              </div>
            </div>

            <div className="rounded-md border border-line bg-s1 p-5">
              <div className="text-[11px] font-semibold tracking-[0.06em] text-muted uppercase">
                Buying power
              </div>
              <div className="mt-2 font-num text-[24px] font-semibold text-text tabular-nums">
                {fmtMoney(balances.buying_power)}
              </div>
            </div>

            <div className="rounded-md border border-line bg-s1 p-5">
              <div className="text-[11px] font-semibold tracking-[0.06em] text-muted uppercase">
                Day P&amp;L
              </div>
              <div
                className={[
                  "mt-2 font-num text-[24px] font-semibold tabular-nums",
                  dailyPnlPositive ? "text-gain" : "text-loss",
                ].join(" ")}
              >
                {fmtSignedMoney(balances.daily_pnl)}
              </div>
            </div>
          </div>

          <p className="text-[13px] text-muted">
            Full portfolio dashboard, positions table, and live pollers arrive in Phase 1.
          </p>
        </>
      )}
    </section>
  );
}

function PlaceholderPage({ title }: { title: string }) {
  return (
    <section className="flex flex-col gap-2">
      <h1 className="text-[22px] font-bold text-text">{title}</h1>
      <p className="text-[14px] text-muted">Coming in a later phase.</p>
    </section>
  );
}

export function AppRoutes() {
  return (
    <Routes>
      <Route path="/connect" element={<ConnectPage />} />
      <Route path="/connect/passphrase" element={<PassphrasePage />} />
      <Route path="/unlock" element={<UnlockPage />} />
      {ComponentGallery && (
        <Route
          path="/dev/components"
          element={
            <Suspense fallback={null}>
              <ComponentGallery />
            </Suspense>
          }
        />
      )}

      <Route element={<Shell />}>
        <Route path="/" element={<Navigate to="/portfolio" replace />} />
        <Route path="/portfolio" element={<TempPortfolioPage />} />
        <Route path="/orders" element={<PlaceholderPage title="Orders" />} />
        <Route path="/markets" element={<PlaceholderPage title="Markets" />} />
        <Route path="/instrument/:id" element={<PlaceholderPage title="Instrument" />} />
        <Route path="/watchlists" element={<PlaceholderPage title="Watchlists" />} />
        <Route path="/watchlists/:id" element={<PlaceholderPage title="Watchlist" />} />
        <Route path="/screeners" element={<PlaceholderPage title="Screeners" />} />
        <Route path="/screeners/:id" element={<PlaceholderPage title="Screener" />} />
        <Route path="/options" element={<PlaceholderPage title="Options" />} />
        <Route path="/options/:underlyingId" element={<PlaceholderPage title="Options chain" />} />
        <Route path="/research" element={<PlaceholderPage title="Research" />} />
        <Route path="/research/:id" element={<PlaceholderPage title="Research" />} />
        <Route path="/alerts" element={<PlaceholderPage title="Alerts" />} />
        <Route path="/settings" element={<PlaceholderPage title="Settings" />} />
      </Route>

      <Route path="*" element={<Navigate to="/portfolio" replace />} />
    </Routes>
  );
}
