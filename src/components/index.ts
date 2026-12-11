// Shared UI building blocks (docs/UI_SPEC.md §7). Screens compose these.
export { Badge, BADGE_TONE, type BadgeProps, type BadgeTone } from "./Badge";
export { Banner, type BannerProps, type BannerTone } from "./Banner";
export { Button, type ButtonProps, type ButtonSize, type ButtonVariant } from "./Button";
export { Callout, type CalloutProps, type CalloutTone } from "./Callout";
export { Card, type CardProps } from "./Card";
export { Change, type ChangeProps } from "./Change";
export { Checkbox, type CheckboxProps } from "./Checkbox";
export {
  DataTable,
  type DataTableColumn,
  type DataTableDensity,
  type DataTableProps,
} from "./DataTable";
export { decimalSign, type DecimalSign } from "./decimalSign";
export { DensityContext, effectiveDensity } from "./density";
export { EmptyState, type EmptyStateProps } from "./EmptyState";
export { ErrorState, type ErrorStateProps } from "./ErrorState";
export { Field, type FieldProps } from "./Field";
export { IconButton, type IconButtonProps } from "./IconButton";
export { isStale, LastUpdated, type LastUpdatedProps } from "./LastUpdated";
export { LiveRegion } from "./LiveRegion";
export { Money, type MoneyProps } from "./Money";
export { NumberInput, type NumberInputProps } from "./NumberInput";
export {
  PRACTICE_BADGE_LABEL,
  PRACTICE_BADGE_TEXT,
  PracticeBadge,
  type PracticeBadgeProps,
} from "./PracticeBadge";
export { Price, type PriceProps } from "./Price";
export { Qty, type QtyProps } from "./Qty";
export {
  CitationChip,
  RichText,
  type RichTextCitation,
  type RichTextFigure,
  type RichTextProps,
  type RichTextSource,
} from "./RichText";
export { Segmented, type SegmentedOption, type SegmentedProps } from "./Segmented";
export { Select, type SelectOption, type SelectProps } from "./Select";
export { Skeleton, type SkeletonProps } from "./Skeleton";
export {
  ORDER_STATUSES,
  StatusBadge,
  statusTone,
  type OrderStatus,
  type StatusBadgeProps,
} from "./StatusBadge";
export {
  GLOSSARY_QUERY_KEY,
  Term,
  TermCoachContext,
  TermLessonContext,
  type AskCoachAboutTerm,
  type TermProps,
  useGlossary,
} from "./Term";
export { TextInput, type TextInputProps } from "./TextInput";
export { Tile, type TileProps, type TileTone } from "./Tile";
