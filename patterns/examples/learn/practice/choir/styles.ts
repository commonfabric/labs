/** The styles of the page. */

export const quiet =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const heading = "margin:0;font-size:1.25rem";
export const column =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem";
export const line =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 0.75rem";

/** A song on its own line of the programme. */
export const stave =
  "display:flex;align-items:baseline;gap:0.75rem;padding-bottom:0.375rem;border-bottom:1px solid var(--cf-theme-color-border)";

export const songRow =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.625rem;padding-bottom:1rem;border-bottom:1px solid var(--cf-theme-color-border)";
export const field =
  "box-sizing:border-box;min-width:0;min-height:2.5rem;padding:0 0.6rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-background);color:inherit;font-family:inherit;font-size:1rem";
export const submit =
  "justify-self:start;min-height:2.5rem;padding:0 1rem;border:0;border-radius:var(--cf-theme-border-radius);font-family:inherit;font-size:1rem;font-weight:600;cursor:pointer;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)";

export const card =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-top:6px solid var(--cf-theme-color-primary);border-radius:0.25rem;background-color:var(--cf-theme-color-surface)";

/** The box of one voice. It is dashed if somebody is missing there. */
export function voiceBox(missing: boolean): string {
  const look = missing
    ? "border:2px dashed var(--cf-theme-color-primary)"
    : "border:2px solid transparent;background-color:var(--cf-theme-color-primary-soft)";
  return `box-sizing:border-box;min-width:0;padding:0.5rem 0.75rem;border-radius:0.5rem;overflow-wrap:anywhere;${look}`;
}

/** A button for a choice, filled while it is chosen. */
export function choice(chosen: boolean): string {
  const look = chosen
    ? "border-color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-soft)"
    : "border-color:var(--cf-theme-color-border);background-color:transparent";
  return `min-height:2.5rem;padding:0.375rem 0.875rem;border-width:1px;border-style:solid;border-radius:1.25rem;font-family:inherit;font-size:1rem;text-align:left;overflow-wrap:anywhere;color:var(--cf-theme-color-text);cursor:pointer;${look}`;
}
