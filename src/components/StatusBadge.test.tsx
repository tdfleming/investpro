import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { BadgeTone } from "./Badge";
import { ORDER_STATUSES, StatusBadge, statusTone, type OrderStatus } from "./StatusBadge";

// UI_SPEC §5.4 status badge colours, spelled out independently of the implementation.
const EXPECTED: Record<OrderStatus | "UNKNOWN", BadgeTone> = {
  NEW: "info",
  PENDING_NEW: "info",
  QUEUED: "info",
  PENDING_TRIGGER: "info",
  PARTIALLY_FILLED: "info",
  FILLED: "gain",
  REJECTED: "loss",
  EXPIRED: "loss",
  STOPPED: "loss",
  SUSPENDED: "loss",
  CANCELED: "neutral",
  REPLACED: "neutral",
  DONE_FOR_DAY: "neutral",
  PENDING_CANCEL: "neutral",
  PENDING_REPLACE: "neutral",
  CALCULATED: "neutral",
  OTHER: "neutral",
  UNKNOWN: "live",
};

describe("StatusBadge", () => {
  it("covers every OrderStatus", () => {
    expect(new Set(ORDER_STATUSES)).toEqual(
      new Set(Object.keys(EXPECTED).filter((k) => k !== "UNKNOWN")),
    );
  });

  it.each([...ORDER_STATUSES, "UNKNOWN" as const])("maps %s", (status) => {
    expect(statusTone(status)).toBe(EXPECTED[status]);
    render(<StatusBadge status={status} />);
    // Badge text is the enum with "_" kept.
    const el = screen.getByText(status);
    expect(el).toHaveAttribute("data-tone", EXPECTED[status]);
  });

  it("accepts a label override (UNKNOWN · CHECKING)", () => {
    render(<StatusBadge status="UNKNOWN" label="UNKNOWN · CHECKING" />);
    expect(screen.getByText("UNKNOWN · CHECKING")).toHaveAttribute("data-tone", "live");
  });
});
