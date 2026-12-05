// Shared classes for text-like controls (UI_SPEC §3: inputs 40 px, radius --r-sm).
export const INPUT_BASE =
  "h-10 w-full rounded-sm border border-line bg-bg px-3 text-[14px] text-text " +
  "placeholder:text-muted transition-colors duration-150 ease-out hover:border-muted " +
  "disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:border-line " +
  "aria-[invalid=true]:border-loss";
