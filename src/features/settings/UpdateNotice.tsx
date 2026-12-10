// Status-bar "Update available" notice (UI_SPEC §4 status bar, task P8-04). Shown only
// when the launch check (prod build) or a manual check found a newer version. It links to
// Settings → Updates; it never installs anything.
import { Link } from "react-router-dom";
import { useAvailableUpdate, useUpdateAvailableEvent } from "./availableUpdate";

export const UPDATE_NOTICE = "Update available";
export const UPDATES_ANCHOR = "updates";
export const noticeLabel = (version: string) =>
  `Update available: InvestPro ${version}. Open Settings, Updates.`;

export function UpdateNotice() {
  useUpdateAvailableEvent();
  const offer = useAvailableUpdate().data;
  if (!offer?.available || !offer.version) return null;
  return (
    <Link
      to={{ pathname: "/settings", hash: `#${UPDATES_ANCHOR}` }}
      aria-label={noticeLabel(offer.version)}
      className="font-medium text-accent-text hover:underline"
    >
      {UPDATE_NOTICE}
    </Link>
  );
}
