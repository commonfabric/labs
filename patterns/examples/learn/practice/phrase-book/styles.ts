/** The look of the page. */

/** A phrase stands in a speech bubble, with one square corner near its tail. */
export const bubbleStyle =
  "display:grid;gap:0.25rem;justify-self:start;min-width:12rem;max-width:100%;box-sizing:border-box;padding:0.875rem 1.25rem;border:0;border-radius:1.5rem 1.5rem 1.5rem 0;font-family:inherit;text-align:left;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-primary-subtle);cursor:pointer";

export const phraseStyle =
  "font-size:1.5rem;line-height:1.35;font-weight:600;overflow-wrap:anywhere";

export const mutedStyle =
  "color:var(--cf-theme-color-text-muted);overflow-wrap:anywhere";

/** The chosen situation or language is filled, like a pressed sign. */
export function signStyle(chosen: boolean): string {
  const look = chosen
    ? "color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)"
    : "color:var(--cf-theme-color-text);background-color:transparent";
  return `display:grid;justify-items:center;gap:0.25rem;min-width:0;min-height:2.75rem;padding:0.625rem 0.25rem;border:2px solid var(--cf-theme-color-primary);border-radius:0.75rem;font-family:inherit;font-size:0.9375rem;font-weight:600;cursor:pointer;${look}`;
}

export const inputStyle =
  "box-sizing:border-box;width:100%;padding:0.625rem 0.75rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";
