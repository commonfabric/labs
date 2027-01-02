/** The styles of the page. */

export const quiet =
  "margin:0;color:var(--cf-theme-color-text-muted);font-size:0.875rem";
export const heading = "margin:0.5rem 0 0;font-size:1rem";

/** The frame around the paper, wide enough to notice a line that leaves it. */
export const frame =
  "position:relative;padding:1.25rem;background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:0.25rem;user-select:none";

/** Covers the element around it and takes the pointer. */
export const over = "position:absolute;inset:0;cursor:crosshair";

export const wall =
  "display:grid;grid-template-columns:repeat(auto-fill,minmax(7rem,1fr));align-items:start;gap:1rem";

/** A pot of paint, with a ring around the chosen one. */
export function pot(color: string, chosen: boolean): string {
  const ring = chosen ? "primary" : "border";
  return `width:2.25rem;height:2.25rem;padding:0;border:3px solid var(--cf-theme-color-${ring});` +
    `border-radius:50%;background-color:${color};cursor:pointer;` +
    `transform:scale(${chosen ? 1.15 : 1})`;
}
