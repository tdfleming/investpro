// Shared fixtures for the Omni tests (not shipped: only *.test.tsx import this).
import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { createQueryClient } from "../../lib/queryClient";
import type { Order, OrderDraft, Settings, ValidationResult } from "../../lib/types";

export const ACCOUNT = 19816;

export const SETTINGS: Settings = {
  density: "compact",
  defaultOrderType: "LIMIT",
  defaultTif: "DAY",
  notificationsAlerts: true,
  notificationsExpiry: true,
  trayMode: false,
  omniDockWidth: 460,
  safetyTourSeen: true,
};

export function draft(overrides: Partial<OrderDraft> = {}): OrderDraft {
  return {
    draftId: "d-1",
    symbol: "AAPL",
    side: "BUY",
    quantity: "1",
    orderType: "LIMIT",
    limitPrice: "150.00",
    timeInForce: "DAY",
    strategy: "SOR",
    extendedHours: false,
    source: "omni",
    ...overrides,
  };
}

export function okValidation(
  d: OrderDraft,
  summary = "BUY 1 AAPL LMT 150.00 DAY · OPEN",
): ValidationResult {
  return {
    ok: true,
    fieldErrors: {},
    planned: [
      {
        draftId: d.draftId,
        clientOrderId: "ip-x",
        side: d.side,
        quantity: d.quantity,
        positionIntent: "OPEN",
        summary,
      },
    ],
    short: null,
  };
}

export function order(overrides: Partial<Order> = {}): Order {
  return {
    id: "o-1",
    client_order_id: "ip-0193a1b2-c3d4-7e5f-a7f2",
    account_id: ACCOUNT,
    symbol: "AAPL",
    instrument_id: "inst-aapl",
    instrument_type: "COMMON_STOCK",
    side: "BUY",
    status: "NEW",
    order_type: "LIMIT",
    time_in_force: "DAY",
    quantity: "10",
    filled_quantity: "0",
    leaves_quantity: "10",
    limit_price: "170.00",
    strategy: { type: "SOR" },
    details: [],
    venue: "XNAS",
    created_at: "2026-12-07T14:30:00Z",
    updated_at: "2026-12-07T14:30:05Z",
    ...overrides,
  };
}

function LocationProbe() {
  const loc = useLocation();
  return (
    <>
      <span data-testid="location">{loc.pathname}</span>
      <span data-testid="location-state">{JSON.stringify(loc.state ?? null)}</span>
    </>
  );
}

export function renderWithProviders(ui: ReactNode, client: QueryClient = createQueryClient()) {
  const result = render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/portfolio"]}>
        <Routes>
          <Route
            path="*"
            element={
              <>
                {ui}
                <LocationProbe />
              </>
            }
          />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { ...result, client };
}
