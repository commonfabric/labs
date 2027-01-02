/** The look of texts, fields and buttons. */

export const MUTED =
  "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
export const FIELD =
  "box-sizing:border-box;width:100%;min-width:0;min-height:2.75rem;font-size:1rem";
export const LABEL = "display:grid;gap:0.25rem;font-size:0.875rem;min-width:0";
export const PUT_IN =
  "flex:1;padding:0 0.5rem;white-space:nowrap;min-height:2.75rem;border:1px solid var(--cf-theme-color-accent);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground);font-size:1rem;font-weight:600;cursor:pointer";
export const TAKE_OUT =
  "flex:1;padding:0 0.5rem;white-space:nowrap;min-height:2.75rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:transparent;color:inherit;font-size:1rem;cursor:pointer";

export function centsStyle(cents: number): string {
  const color = cents < 0 ? "text-muted" : "primary";
  return `color:var(--cf-theme-color-${color});font-weight:600;white-space:nowrap;font-variant-numeric:tabular-nums`;
}
