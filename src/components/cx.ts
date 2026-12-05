/** Joins truthy class names. Tiny local helper so components need no extra dependency. */
export function cx(...parts: Array<string | false | null | undefined>): string {
  return parts.filter(Boolean).join(" ");
}
