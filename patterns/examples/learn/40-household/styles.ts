/** The styles that several parts of the page share. */

export const card =
  "display:grid;grid-template-columns:minmax(0,1fr);gap:0.75rem;padding:1rem;box-sizing:border-box;border:1px solid var(--cf-theme-color-border);border-radius:1.25rem;background-color:var(--cf-theme-color-surface)";
export const heading =
  "margin:0;font-size:0.9375rem;color:var(--cf-theme-color-primary)";
export const row =
  "display:flex;align-items:center;gap:0.75rem;min-height:2.75rem";
export const grow = "flex:1;min-width:0;overflow-wrap:anywhere";
export const quiet =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const wrap = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";

/** A round choice, filled when it is chosen. Its text wraps if it is long. */
export function chip(chosen: boolean): string {
  const look = chosen
    ? "border-color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-soft)"
    : "border-color:var(--cf-theme-color-border);background-color:var(--cf-theme-color-background)";
  return `min-height:2.5rem;padding:0.375rem 0.875rem;border-width:1px;border-style:solid;border-radius:1.25rem;font-family:inherit;font-size:0.9375rem;text-align:left;color:var(--cf-theme-color-text);cursor:pointer;${look}`;
}

/** A button for the main action of a row, filled if it is the viewer's turn. */
export function action(filled: boolean): string {
  const look = filled
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : "background-color:transparent;color:var(--cf-theme-color-primary)";
  return `min-height:2.5rem;padding:0.375rem 0.875rem;border:1px solid var(--cf-theme-color-primary);border-radius:var(--cf-theme-border-radius);font-family:inherit;font-size:1rem;cursor:pointer;${look}`;
}

/** A small button that removes a row. */
export const cross =
  "min-width:2.5rem;min-height:2.5rem;border:0;background-color:transparent;color:var(--cf-theme-color-text-muted);font-size:1.125rem;cursor:pointer";
