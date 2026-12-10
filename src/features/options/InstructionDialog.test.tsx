import { QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../lib/queryClient";
import type { InstructionList, InstructionResult, Position } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import {
  ACCEPTED_TITLE,
  CANCELLED_TEXT,
  DIALOG_TITLE,
  InstructionDialog,
  REJECTED_KEPT,
  REJECTED_TITLE,
  REVIEW_LABEL,
  UNKNOWN_TITLE,
} from "./InstructionDialog";
import {
  contractsText,
  heldAvailable,
  instructionSchema,
  isInstructable,
  MSG,
  tooManyMessage,
} from "./instructionSchema";
import {
  EMPTY_TEXT,
  InstructionsList,
  instructionRows,
  statusTone,
  UNKNOWN_DETAIL,
} from "./InstructionsList";

type Handler = (args: Record<string, unknown> | undefined) => Promise<unknown>;
let handlers: Record<string, Handler> = {};
const invoke = vi.fn((cmd: string, args?: Record<string, unknown>) => {
  const h = handlers[cmd];
  return h ? h(args) : Promise.resolve(undefined);
});
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args),
}));

const OSI = "TSLA  270115C00250000";
const OPT_ID = "e5e6e7e8-f5f6-a5a6-b5b6-b7b8b9babcbe";

function position(over: Partial<Position> = {}): Position {
  return {
    account_id: 19816,
    instrument_id: OPT_ID,
    instrument_type: "OPTION",
    symbol: OSI,
    position_type: "LONG",
    quantity: "2",
    available_quantity: "2",
    market_value: "800.00",
    underlying_instrument_id: "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab",
    ...over,
  };
}

function renderDialog(p = position(), onClose = vi.fn()) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <InstructionDialog position={p} onClose={onClose} />
    </QueryClientProvider>,
  );
  return onClose;
}

function submits() {
  return invoke.mock.calls.filter(([cmd]) => cmd === "submit_option_instruction");
}

beforeEach(() => {
  invoke.mockClear();
  handlers = {};
  useSessionStore.getState().setSession({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [19816],
    selectedAccountId: 19816,
  });
});

describe("InstructionDialog (UI_SPEC §5.7)", () => {
  it("shows the exact OSI symbol read-only in mono with white-space: pre", () => {
    renderDialog();
    const dialog = screen.getByRole("dialog", { name: DIALOG_TITLE });
    const osi = within(dialog).getByTestId("instruction-osi");
    expect(osi.textContent).toBe(OSI);
    expect(osi).toHaveStyle({ whiteSpace: "pre" });
    expect(osi.className).toContain("font-num");
    expect(within(dialog).queryByRole("textbox", { name: /^contract$/i })).toBeNull();
    expect(screen.getByRole("radio", { name: "Exercise" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "Do not exercise" })).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "Contrary exercise" })).not.toBeChecked();
    expect(screen.getByRole("textbox", { name: "Quantity (contracts)" })).toHaveValue("2");
  });

  it("refuses a quantity above the held amount without calling Rust", async () => {
    const user = userEvent.setup();
    renderDialog();
    const qty = screen.getByRole("textbox", { name: "Quantity (contracts)" });
    await user.clear(qty);
    await user.type(qty, "3");
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    expect(await screen.findByText(tooManyMessage("2"))).toBeInTheDocument();
    await user.clear(qty);
    await user.type(qty, "0");
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    expect(await screen.findByText(MSG.qtyPositive)).toBeInTheDocument();
    expect(submits()).toHaveLength(0);
  });

  it("accepted: sends the exact request and shows the status", async () => {
    const user = userEvent.setup();
    const result: InstructionResult = {
      status: "accepted",
      clientInstructionId: "ipi-1",
      instruction: {
        id: "b-1",
        account_id: 19816,
        client_instruction_id: "ipi-1",
        instruction_type: "DO_NOT_EXERCISE",
        instrument_id: OPT_ID,
        symbol: OSI,
        quantity: "1",
        status: "SENT",
      },
    };
    handlers.submit_option_instruction = () => Promise.resolve(result);
    renderDialog();
    await user.click(screen.getByRole("radio", { name: "Do not exercise" }));
    const qty = screen.getByRole("textbox", { name: "Quantity (contracts)" });
    await user.clear(qty);
    await user.type(qty, "1");
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    expect(await screen.findByText(ACCEPTED_TITLE)).toBeInTheDocument();
    expect(submits()).toEqual([
      [
        "submit_option_instruction",
        {
          req: {
            instrumentId: OPT_ID,
            osiSymbol: OSI,
            instructionType: "DO_NOT_EXERCISE",
            quantity: "1",
          },
        },
      ],
    ]);
    // Something was sent: this dialog can't send again.
    expect(screen.getByRole("button", { name: REVIEW_LABEL })).toBeDisabled();
  });

  it("rejected: shows the reason at once in a red callout and allows a corrected retry", async () => {
    const user = userEvent.setup();
    handlers.submit_option_instruction = () =>
      Promise.resolve({
        status: "rejected",
        clientInstructionId: "ipi-2",
        rejection: {
          reason: "DNE_NOT_ON_EXPIRY",
          description: "DO_NOT_EXERCISE must be submitted on the contract's expiration date",
        },
      } satisfies InstructionResult);
    renderDialog();
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-tone", "loss");
    expect(alert).toHaveTextContent(REJECTED_TITLE);
    expect(alert).toHaveTextContent(
      "DO_NOT_EXERCISE must be submitted on the contract's expiration date",
    );
    expect(alert).toHaveTextContent("DNE_NOT_ON_EXPIRY");
    expect(alert).toHaveTextContent(REJECTED_KEPT);
    expect(screen.getByRole("button", { name: REVIEW_LABEL })).toBeEnabled();
  });

  it("unknown: warns and blocks a second send from this dialog", async () => {
    const user = userEvent.setup();
    handlers.submit_option_instruction = () =>
      Promise.resolve({ status: "unknown", clientInstructionId: "ipi-3" });
    renderDialog();
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-tone", "live");
    expect(alert).toHaveTextContent(UNKNOWN_TITLE);
    expect(alert).toHaveTextContent("Nothing was retried.");
    expect(screen.getByRole("button", { name: REVIEW_LABEL })).toBeDisabled();
  });

  it("the native dialog's safe button: nothing sent", async () => {
    const user = userEvent.setup();
    handlers.submit_option_instruction = () =>
      Promise.reject({ kind: "cancelled_by_user", message: "Cancelled. Nothing was sent." });
    renderDialog();
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    expect(await screen.findByText(CANCELLED_TEXT)).toBeInTheDocument();
  });

  it("shows Rust's refusals: blocked as a callout, field errors on the field", async () => {
    const user = userEvent.setup();
    handlers.submit_option_instruction = () =>
      Promise.reject({
        kind: "blocked",
        message: "Turn on live trading to submit.",
        requestId: "rid-5",
      });
    renderDialog();
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Turn on live trading to submit.");
    expect(alert).toHaveTextContent("Request ID: rid-5");
    expect(alert).toHaveAttribute("data-tone", "loss");

    handlers.submit_option_instruction = () =>
      Promise.reject({
        kind: "validation",
        message: "Some fields need attention.",
        details: { quantity: "You hold 1 contract available to instruct. Enter 1 or fewer." },
      });
    await user.click(screen.getByRole("button", { name: REVIEW_LABEL }));
    expect(
      await screen.findByText("You hold 1 contract available to instruct. Enter 1 or fewer."),
    ).toBeInTheDocument();
  });

  it("a fast double click starts only one instruction", async () => {
    let finish: (r: InstructionResult) => void = () => undefined;
    handlers.submit_option_instruction = () =>
      new Promise<InstructionResult>((resolve) => {
        finish = resolve;
      });
    renderDialog();
    const review = screen.getByRole("button", { name: REVIEW_LABEL });
    fireEvent.click(review);
    fireEvent.click(review);
    // Two submits that arrive before the button is disabled (e.g. Enter and a click in the
    // same frame): only the synchronous guard can stop the second.
    const form = screen.getByRole("form", { name: DIALOG_TITLE });
    fireEvent.submit(form);
    fireEvent.submit(form);
    await waitFor(() => expect(submits()).toHaveLength(1));
    // Give a second (wrongly started) submit every chance to reach the IPC layer.
    await new Promise((r) => setTimeout(r, 50));
    expect(submits()).toHaveLength(1);
    finish({ status: "unknown", clientInstructionId: "ipi-9" });
    expect(await screen.findByText(UNKNOWN_TITLE)).toBeInTheDocument();
    expect(submits()).toHaveLength(1);
  });

  it("Escape and Close close it", async () => {
    const user = userEvent.setup();
    const onClose = renderDialog();
    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
    await user.click(screen.getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("traps Tab inside the dialog; the radio group is one Tab stop (P7-05)", async () => {
    const user = userEvent.setup();
    // Focusable page content outside the dialog, before and after it.
    const before = document.createElement("button");
    const after = document.createElement("button");
    document.body.prepend(before);
    document.body.append(after);
    renderDialog();
    const dialog = screen.getByRole("dialog", { name: DIALOG_TITLE });
    const checked = within(dialog).getByRole("radio", { checked: true });
    expect(checked).toHaveFocus();
    const review = within(dialog).getByRole("button", { name: REVIEW_LABEL });
    // Shift+Tab from the first stop (the checked radio) wraps to the last button.
    await user.tab({ shift: true });
    expect(review).toHaveFocus();
    // Tab from the last stop wraps back to the radio group, never leaving the dialog.
    await user.tab();
    expect(checked).toHaveFocus();
    for (let i = 0; i < 6; i++) {
      await user.tab();
      expect(dialog.contains(document.activeElement)).toBe(true);
    }
    // With a later radio checked, that radio is the first stop: Shift+Tab still wraps.
    const radios = within(dialog).getAllByRole("radio");
    await user.click(radios[1]);
    expect(radios[1]).toHaveFocus();
    await user.tab({ shift: true });
    expect(review).toHaveFocus();
    before.remove();
    after.remove();
  });

  it("gives focus back to the opener when it closes (P7-05)", () => {
    const opener = document.createElement("button");
    opener.textContent = "Instruction…";
    document.body.appendChild(opener);
    opener.focus();
    const qc = createQueryClient();
    const { unmount } = render(
      <QueryClientProvider client={qc}>
        <InstructionDialog position={position()} onClose={vi.fn()} />
      </QueryClientProvider>,
    );
    expect(opener).not.toHaveFocus();
    unmount();
    expect(opener).toHaveFocus();
    opener.remove();
  });
});

describe("instruction form rules", () => {
  it("held, instructable and messages", () => {
    expect(isInstructable(position())).toBe(true);
    expect(isInstructable(position({ position_type: "SHORT", quantity: "-1" }))).toBe(false);
    expect(isInstructable(position({ instrument_type: "COMMON_STOCK" }))).toBe(false);
    expect(heldAvailable(position({ quantity: "5", available_quantity: "3" }))).toBe("3");
    expect(heldAvailable(position({ quantity: "2", available_quantity: "0" }))).toBe("0");
    expect(contractsText("1")).toBe("1 contract");
    expect(tooManyMessage("2")).toBe(
      "You hold 2 contracts available to instruct. Enter 2 or fewer.",
    );
    const schema = instructionSchema("2");
    expect(schema.safeParse({ instructionType: "EXERCISE", quantity: "2" }).success).toBe(true);
    expect(schema.safeParse({ instructionType: "EXERCISE", quantity: "1.5" }).success).toBe(false);
    expect(schema.safeParse({ instructionType: "EXERCISE", quantity: "3" }).success).toBe(false);
    expect(schema.safeParse({ instructionType: "EXPLODE", quantity: "1" }).success).toBe(false);
  });
});

const LIST: InstructionList = {
  remote: [
    {
      id: "b-1",
      account_id: 19816,
      client_instruction_id: "ipi-a",
      instruction_type: "EXERCISE",
      instrument_id: OPT_ID,
      symbol: OSI,
      quantity: "2",
      status: "SENT",
      created_at: "2026-12-09T14:30:00Z",
      updated_at: "2026-12-09T14:30:00Z",
    },
  ],
  localRejected: [
    {
      clientInstructionId: "ipi-r",
      instrumentId: OPT_ID,
      osiSymbol: OSI,
      instructionType: "DO_NOT_EXERCISE",
      quantity: "1",
      status: "REJECTED",
      rejectionReason: "DUPLICATE_INSTRUCTION",
      rejectionDescription: "Duplicate exercise instruction",
      createdAt: "2026-12-09T14:31:00Z",
      updatedAt: "2026-12-09T14:31:00Z",
    },
    {
      clientInstructionId: "ipi-u",
      instrumentId: OPT_ID,
      osiSymbol: OSI,
      instructionType: "EXERCISE",
      quantity: "1",
      status: "UNKNOWN",
      createdAt: "2026-12-09T14:32:00Z",
      updatedAt: "2026-12-09T14:32:00Z",
    },
  ],
};

describe("InstructionsList", () => {
  it("merges local REJECTED / UNKNOWN rows (first) with ClearStreet's", () => {
    const rows = instructionRows(LIST);
    expect(rows.map((r) => [r.key, r.status])).toEqual([
      ["ipi-u", "UNKNOWN"],
      ["ipi-r", "REJECTED"],
      ["ipi-a", "SENT"],
    ]);
    expect(rows[0].detail).toBe(UNKNOWN_DETAIL);
    expect(rows[1].detail).toBe("Duplicate exercise instruction (DUPLICATE_INSTRUCTION)");
    expect(rows[1].type).toBe("Do not exercise");
    expect(statusTone("REJECTED")).toBe("loss");
    expect(statusTone("UNKNOWN")).toBe("live");
    expect(statusTone("ACCEPTED")).toBe("gain");
    expect(statusTone("SOMETHING_NEW")).toBe("outline");
  });

  it("renders the rows with exact OSI symbols and status badges", async () => {
    handlers.list_option_instructions = () => Promise.resolve(LIST);
    render(
      <QueryClientProvider client={createQueryClient()}>
        <InstructionsList />
      </QueryClientProvider>,
    );
    const table = await screen.findByRole("table", { name: "Option instructions" });
    // Exact text: the default normalizer would collapse the OSI double space.
    const cells = within(table).getAllByText(OSI, { normalizer: (t) => t });
    expect(cells).toHaveLength(3);
    expect(cells[0].textContent).toBe(OSI);
    expect(within(table).getByText("REJECTED")).toHaveAttribute("data-tone", "loss");
    expect(within(table).getByText(UNKNOWN_DETAIL)).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("list_option_instructions", undefined);
  });

  it("empty and refresh", async () => {
    const user = userEvent.setup();
    handlers.list_option_instructions = () => Promise.resolve({ remote: [], localRejected: [] });
    render(
      <QueryClientProvider client={createQueryClient()}>
        <InstructionsList />
      </QueryClientProvider>,
    );
    expect(await screen.findByText(EMPTY_TEXT)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    await waitFor(() =>
      expect(invoke.mock.calls.filter(([c]) => c === "list_option_instructions")).toHaveLength(2),
    );
  });
});
