import type { ComponentPropsWithRef } from "react";
import { cx } from "./cx";
import { INPUT_BASE } from "./inputStyles";

export type TextInputProps = Omit<ComponentPropsWithRef<"input">, "type"> & {
  type?: "text" | "password" | "search" | "email" | "url" | "date" | "datetime-local" | "time";
};

/** UI_SPEC §7 TextInput: a styled native `<input>`. Wrap it in `Field` for a label. */
export function TextInput({ type = "text", className, ...rest }: TextInputProps) {
  return <input type={type} className={cx(INPUT_BASE, className)} {...rest} />;
}
