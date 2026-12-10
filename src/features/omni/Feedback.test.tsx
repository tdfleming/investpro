import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { FEEDBACK_COPY, Feedback, useFeedbackStore } from "./Feedback";

vi.mock("../../lib/ipc", () => ({ omniFeedback: vi.fn() }));

beforeEach(() => {
  vi.mocked(ipc.omniFeedback).mockReset();
  useFeedbackStore.setState({ sent: {} });
});

describe("Omni feedback (P8-05)", () => {
  it("thumbs up with a comment sends once, then thanks and locks", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniFeedback).mockResolvedValue(undefined);
    render(<Feedback messageId="m-1" />);
    const up = screen.getByRole("button", { name: FEEDBACK_COPY.up });
    const down = screen.getByRole("button", { name: FEEDBACK_COPY.down });
    expect(up).toHaveAttribute("aria-pressed", "false");
    // Choosing a rating sends nothing yet.
    await user.click(up);
    expect(ipc.omniFeedback).not.toHaveBeenCalled();
    expect(up).toHaveAttribute("aria-pressed", "true");
    await user.type(screen.getByLabelText(FEEDBACK_COPY.comment), "Clear answer");
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.send }));
    expect(ipc.omniFeedback).toHaveBeenCalledTimes(1);
    expect(ipc.omniFeedback).toHaveBeenCalledWith("m-1", "up", "Clear answer");
    expect(await screen.findByRole("status")).toHaveTextContent(FEEDBACK_COPY.thanks);
    expect(up).toBeDisabled();
    expect(down).toBeDisabled();
    expect(screen.queryByRole("button", { name: FEEDBACK_COPY.send })).not.toBeInTheDocument();
  });

  it("a blank comment is left out", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniFeedback).mockResolvedValue(undefined);
    render(<Feedback messageId="m-2" />);
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.down }));
    await user.type(screen.getByLabelText(FEEDBACK_COPY.comment), "   ");
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.send }));
    expect(ipc.omniFeedback).toHaveBeenCalledWith("m-2", "down", undefined);
  });

  it("shows the error on failure and allows another try", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniFeedback)
      .mockRejectedValueOnce({
        kind: "api",
        message: "ClearStreet couldn't save that feedback.",
        requestId: "req-9",
      })
      .mockResolvedValue(undefined);
    render(<Feedback messageId="m-3" />);
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.up }));
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.send }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("ClearStreet couldn't save that feedback.");
    expect(alert).toHaveTextContent("req-9");
    expect(screen.queryByText(FEEDBACK_COPY.thanks)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.send }));
    expect(await screen.findByRole("status")).toHaveTextContent(FEEDBACK_COPY.thanks);
    expect(ipc.omniFeedback).toHaveBeenCalledTimes(2);
  });

  it("a message already rated (e.g. shown again) stays locked", () => {
    useFeedbackStore.setState({ sent: { "m-4": "down" } });
    render(<Feedback messageId="m-4" />);
    expect(screen.getByRole("button", { name: FEEDBACK_COPY.down })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(screen.getByRole("button", { name: FEEDBACK_COPY.up })).toBeDisabled();
    expect(screen.getByText(FEEDBACK_COPY.thanks)).toBeInTheDocument();
  });

  it("Cancel clears the choice without sending", async () => {
    const user = userEvent.setup();
    render(<Feedback messageId="m-5" />);
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.up }));
    await user.click(screen.getByRole("button", { name: FEEDBACK_COPY.cancel }));
    expect(screen.queryByLabelText(FEEDBACK_COPY.comment)).not.toBeInTheDocument();
    expect(ipc.omniFeedback).not.toHaveBeenCalled();
  });
});
