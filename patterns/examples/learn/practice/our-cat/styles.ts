/** The styles of the page. */

export const PAGE =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1.25rem;box-sizing:border-box;width:100%;max-width:64rem;margin:0 auto;padding:1.25rem 1rem 3rem;overflow-wrap:anywhere";
/** Two or three columns on a wide screen, and one on a phone. */
export const COLUMNS =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.25rem";
export const CARD =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.875rem;box-sizing:border-box;min-width:0;flex:1 1 19rem;padding:1.125rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)";

/** The sheet is paper in both schemes, so it has colors of its own. */
export const PAPER =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.875rem;box-sizing:border-box;min-width:0;padding:1.5rem 1.25rem;border-radius:0.25rem;background-color:#fff9df;color:#3d3222;box-shadow:0 3px 12px #0003;position:relative";
export const TAPE =
  "position:absolute;top:-0.5rem;left:50%;width:5.5rem;height:1.25rem;margin-left:-2.75rem;background-color:#d8c47acc;transform:rotate(-2deg)";
export const PARTS =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.25rem 2rem";
export const PART =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;flex:1 1 15rem;min-width:0";

export const HEADING = "margin:0;font-size:1.125rem;font-weight:650";
export const SUBHEADING = "margin:0;font-size:0.9375rem;font-weight:650";
export const QUIET =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const LIST = "display:grid;gap:0.5rem;margin:0;padding:0";
export const ROW =
  "display:flex;align-items:start;justify-content:space-between;gap:0.75rem";
export const GROW = "flex:1;min-width:0";
/** "Remove" opens to the left of "More", so the row keeps its height. */
export const MORE =
  "display:flex;flex-direction:row-reverse;align-items:center;gap:0.5rem;height:1.75rem;margin:-0.125rem 0";
export const OPEN =
  "padding:0.25rem 0;border:0;background-color:transparent;color:inherit;font-family:inherit;font-size:0.875rem;text-decoration:underline;cursor:pointer";

/**
 * For a native button. A name from a profile can be private, and a `cf-button`
 * beside it then refuses a label that the page computes.
 */
export const REMOVE =
  "height:1.75rem;padding:0 0.625rem;border:1px solid var(--cf-theme-color-primary);border-radius:0.5rem;background-color:transparent;color:var(--cf-theme-color-primary);font-family:inherit;font-size:0.8125rem;white-space:nowrap;cursor:pointer";

export const FORM = "display:flex;flex-wrap:wrap;align-items:end;gap:0.625rem";
export const LABEL =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;flex:1 1 8.5rem;min-width:0;font-size:0.875rem";
export const FIELD =
  "box-sizing:border-box;width:100%;min-width:0;height:2.5rem;padding:0 0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:inherit;font-family:inherit;font-size:1rem";
export const SUBMIT =
  "height:2.5rem;padding:0 1rem;border:1px solid var(--cf-theme-color-primary);border-radius:0.5rem;background-color:transparent;color:var(--cf-theme-color-primary);font-family:inherit;font-size:1rem;cursor:pointer";

/** The answer at the top. Nobody has to act on a plain "Yes". */
export function answerStyle(count: number): string {
  const color = count === 1 ? "text" : "primary";
  return `margin:0;font-size:3rem;line-height:1.1;font-weight:750;color:var(--cf-theme-color-${color})`;
}

/** The days until a vaccination, which stand out from a month before. */
export function dueStyle(days: number): string {
  return days <= 30
    ? "white-space:nowrap;font-weight:650;color:var(--cf-theme-color-primary)"
    : "white-space:nowrap;color:var(--cf-theme-color-text-muted)";
}
