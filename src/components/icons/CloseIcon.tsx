import { SvgIcon, type IconProps } from "./SvgIcon";

/** Close / dismiss "x". */
export function CloseIcon(props: IconProps) {
  return (
    <SvgIcon {...props}>
      <path d="M6 6l12 12" />
      <path d="M18 6 6 18" />
    </SvgIcon>
  );
}
