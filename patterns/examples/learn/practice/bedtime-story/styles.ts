/** The looks of the book and of the loose page beside it. */

import type { Page } from "./story.ts";

export const mutedStyle =
  "margin:0;color:var(--cf-theme-color-text-muted);font-size:0.9375rem";

export const rowStyle =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";

export const bookStyle = "display:grid;gap:1.25rem";

/** The family's lines are set apart from those of the model. */
export function pageStyle(teller: Page["teller"]): string {
  const look = teller === "family"
    ? "padding-left:1rem;border-left:3px solid var(--cf-theme-color-primary);font-style:italic"
    : "padding-left:0";
  return `margin:0;min-width:0;white-space:pre-wrap;overflow-wrap:anywhere;font-family:Georgia, serif;font-size:1.25rem;line-height:1.65;${look}`;
}

/** A dashed frame while there is a page to wait for or to read. */
export function looseStyle(open: boolean): string {
  return open
    ? "padding:1.25rem;border:2px dashed var(--cf-theme-color-primary);border-radius:var(--cf-theme-border-radius)"
    : "display:grid;gap:0.75rem";
}
