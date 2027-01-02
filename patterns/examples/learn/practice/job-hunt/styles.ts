/** The look of the page: calendar leaves, rows and a map of paths. */

export const PAGE =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:2rem 2.5rem;box-sizing:border-box;width:100%;max-width:70rem;margin:0 auto;padding:1.5rem 1rem 3rem";
export const COLUMN =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem;min-width:0";
export const MUTED = "color:var(--cf-theme-color-text-muted)";
export const SMALL =
  "margin:0;font-size:0.9375rem;color:var(--cf-theme-color-text-muted)";
export const BUTTONS =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const LABEL =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const FIELDS =
  "display:grid;grid-template-columns:repeat(auto-fit, minmax(11rem, 1fr));gap:0.75rem";
export const FIELD =
  "box-sizing:border-box;width:100%;min-width:0;min-height:2.5rem;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";
/**
 * It is always in sight, because the row that it is about can be anywhere. So the
 * page shows it only while no row is open: it would cover the fields.
 */
export const NOTICE =
  "position:sticky;bottom:1rem;display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1rem;padding:0.5rem 1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;background-color:var(--cf-theme-color-surface)";
export const MAP =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;padding:1rem 0;border:1px solid var(--cf-theme-color-border);border-radius:1rem;overflow:hidden;background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-primary)";

/** A row that is open has a frame around its fields. */
export function rowStyle(open: boolean): string {
  const look = open
    ? "border:1px solid var(--cf-theme-color-primary);border-radius:0.75rem"
    : "border:1px solid transparent;border-bottom:1px solid var(--cf-theme-color-border)";
  return `display:grid;grid-template-columns:minmax(0, 1fr);${look}`;
}

export const HEAD =
  "display:flex;align-items:center;gap:0.875rem;width:100%;padding:0.75rem;border:0;background-color:transparent;color:inherit;font-family:inherit;font-size:1rem;text-align:left;cursor:pointer";

/** The leaf is filled when there is something to do. */
export function leafStyle(soon: boolean): string {
  const look = soon
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : "background-color:transparent;color:var(--cf-theme-color-text-muted)";
  return `flex:none;box-sizing:border-box;display:grid;justify-items:center;width:3.25rem;padding:0.375rem 0;border:1px solid var(--cf-theme-color-primary);border-radius:0.5rem;font-size:0.75rem;line-height:1.1;${look}`;
}

export function adviceStyle(soon: boolean): string {
  return soon ? "font-weight:600;color:var(--cf-theme-color-primary)" : MUTED;
}

export const BODY =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem;padding:0.25rem 0.75rem 1rem";

export function tabStyle(chosen: boolean): string {
  const look = chosen
    ? "border-bottom:3px solid var(--cf-theme-color-primary);color:var(--cf-theme-color-text);font-weight:600"
    : "border-bottom:3px solid transparent;color:var(--cf-theme-color-text-muted)";
  return `padding:0.5rem 0.25rem;border:0;border-radius:0;background-color:transparent;font-family:inherit;font-size:1rem;cursor:pointer;${look}`;
}
