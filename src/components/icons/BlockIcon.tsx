import { SvgIcon, type IconProps } from "./SvgIcon";

/** Circle with a bar (a blocking fact, UI_SPEC §10.6 step 5). */
export function BlockIcon(props: IconProps) {
  return (
    <SvgIcon {...props}>
      <circle cx="12" cy="12" r="9" />
      <path d="M5.6 5.6l12.8 12.8" />
    </SvgIcon>
  );
}
