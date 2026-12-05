import { SvgIcon, type IconProps } from "./SvgIcon";

/** Filled up triangle (gain arrow, UI_SPEC §1 colour rules). */
export function TriangleUpIcon(props: IconProps) {
  return (
    <SvgIcon {...props}>
      <path d="M12 6 20 18H4Z" fill="currentColor" />
    </SvgIcon>
  );
}
