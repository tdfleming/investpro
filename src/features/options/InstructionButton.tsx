// "Instruction…" button for a held long option contract (UI_SPEC §5.6, §5.7) and the hook
// that owns the dialog. The dialog is rendered by the caller outside any clickable row, so
// clicks and keys inside it never reach the row.
import { useState, type ReactNode } from "react";
import { Button } from "../../components";
import type { Position } from "../../lib/types";
import { InstructionDialog } from "./InstructionDialog";

export const INSTRUCTION_BUTTON_LABEL = "Instruction…";

export function useInstructionDialog(): {
  open: (position: Position) => void;
  dialog: ReactNode;
} {
  const [target, setTarget] = useState<Position | null>(null);
  const dialog = target ? (
    <InstructionDialog
      key={target.instrument_id}
      position={target}
      onClose={() => setTarget(null)}
    />
  ) : null;
  return { open: setTarget, dialog };
}

export function InstructionButton({
  position,
  onOpen,
}: {
  position: Position;
  onOpen: (position: Position) => void;
}) {
  return (
    <Button
      size="sm"
      variant="ghost"
      aria-label={`Instruction for ${position.symbol}`}
      // Inside clickable table rows: don't also activate the row.
      onClick={(e) => {
        e.stopPropagation();
        onOpen(position);
      }}
      onKeyDown={(e) => e.stopPropagation()}
    >
      {INSTRUCTION_BUTTON_LABEL}
    </Button>
  );
}
