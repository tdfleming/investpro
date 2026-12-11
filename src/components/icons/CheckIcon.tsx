import { SvgIcon, type IconProps } from "./SvgIcon";

/** Check mark (a fact that fits the plan, UI_SPEC §10.6 step 5). */
export function CheckIcon(props: IconProps) {
  return (
    <SvgIcon {...props}>
      <path d="M5 12.5l4.5 4.5L19 7.5" />
    </SvgIcon>
  );
}
