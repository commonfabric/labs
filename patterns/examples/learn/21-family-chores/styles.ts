/** The styles of the page. */

export const face =
  "width:2.75rem;height:2.75rem;border-radius:50%;object-fit:cover";
export const big = "font-size:1.75rem;line-height:1";
export const grow = "flex:1;min-width:0";
export const quiet =
  "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
export const heading = "margin:0.75rem 0 0;font-size:1rem";

/** The card of a chore. It is tinted for the person whose turn it is. */
export function cardStyle(mine: boolean): string {
  const look = mine
    ? "background-color:var(--cf-theme-color-primary-soft);border-color:var(--cf-theme-color-primary)"
    : "background-color:var(--cf-theme-color-surface);border-color:var(--cf-theme-color-border)";
  return `display:flex;align-items:center;gap:0.75rem;padding:0.75rem 1rem;border-width:1px;border-style:solid;border-radius:1rem;${look}`;
}
