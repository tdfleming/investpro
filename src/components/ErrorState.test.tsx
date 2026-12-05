import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ErrorState } from "./ErrorState";

describe("ErrorState", () => {
  it("shows message, request ID in mono and Retry", async () => {
    const onRetry = vi.fn();
    render(
      <ErrorState
        error={{ kind: "server", message: "ClearStreet had a problem.", requestId: "req-7f3a" }}
        onRetry={onRetry}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("ClearStreet had a problem.");
    expect(screen.getByText("req-7f3a").className).toContain("font-num");
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
  });

  it("omits the request ID line when there is none", () => {
    render(
      <ErrorState
        error={{ kind: "network", message: "Can't reach ClearStreet." }}
        onRetry={() => {}}
      />,
    );
    expect(screen.queryByText(/Request ID/)).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });
});
