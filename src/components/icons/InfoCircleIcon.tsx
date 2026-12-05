import { SvgIcon, type IconProps } from "./SvgIcon";

/** Info circle (info callouts and banners). */
export function InfoCircleIcon(props: IconProps) {
  return (
    <SvgIcon {...props}>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 11v5.5" />
      <path d="M12 7.5h.01" />
    </SvgIcon>
  );
}
