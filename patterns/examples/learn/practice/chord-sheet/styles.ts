/** The look of the page. */

/** Both layers of a sheet lie in the same cell, so their lines meet. */
export const layerStyle =
  "grid-column:1;grid-row:1;white-space:pre;font-family:var(--cf-theme-mono-font-family);font-size:calc(0.65rem + 0.6vw);line-height:1.35";

/** The tab of the open song is joined to the sheet below it. */
export function tabStyle(open: boolean): string {
  const look = open
    ? "font-weight:700;color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-surface);border-bottom:3px solid var(--cf-theme-color-primary)"
    : "color:var(--cf-theme-color-text-muted);background-color:transparent;border-bottom:3px solid transparent";
  return `min-height:2.75rem;max-width:100%;padding:0.5rem 0.75rem;border:0;border-radius:0.5rem 0.5rem 0 0;font-family:inherit;font-size:0.9375rem;text-align:left;overflow-wrap:anywhere;cursor:pointer;${look}`;
}

/**
 * Puts a key on the circle, with place 0 at the top. It starts in the middle,
 * turns to its place, moves out, and turns back so that its name is upright.
 */
export function keyStyle(
  place: number,
  chosen: boolean,
  used: boolean,
): string {
  const look = chosen
    ? "color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary);border:2px solid var(--cf-theme-color-primary)"
    : used
    ? "color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-primary-subtle);border:2px solid var(--cf-theme-color-primary)"
    : "color:var(--cf-theme-color-text-muted);background-color:transparent;border:2px solid transparent";
  return `position:absolute;left:50%;top:50%;width:3rem;height:3rem;padding:0;transform:translate(-50%, -50%) rotate(${
    place * 30
  }deg) translateY(-7.25rem) rotate(${
    place * -30
  }deg);border-radius:50%;font-family:inherit;font-size:1rem;font-weight:600;cursor:pointer;${look}`;
}
