import { SvgIcon, type IconProps } from "./SvgIcon";

/** Filled down triangle (loss arrow, UI_SPEC §1 colour rules). */
export function TriangleDownIcon(props: IconProps) {
  return (
    <SvgIcon {...props}>
      <path d="M12 18 4 6h16Z" fill="currentColor" />
    </SvgIcon>
  );
}
