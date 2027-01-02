/** The look of the page: a calendar on the wall, and leaves torn from it. */

import type { Can } from "./dinner.ts";

/** The whole page. It is wide if there is a list beside the calendar. */
export function page(wide: boolean): string {
  return `display:grid;grid-template-columns:minmax(0, 1fr);gap:1.25rem;box-sizing:border-box;width:100%;max-width:${
    wide ? "60rem" : "28rem"
  };margin:0 auto;padding:1rem 0.75rem 3rem;overflow-wrap:anywhere`;
}

export const quiet =
  "font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const nameLine = "min-width:0;overflow-wrap:anywhere";
export const heading = "margin:0;font-size:1.125rem";
export const section =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem;align-self:start";
export const paper =
  "box-sizing:border-box;min-width:0;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;overflow:hidden;background-color:var(--cf-theme-color-surface)";

/** The card of the invitation. */
export const card =
  "box-sizing:border-box;min-width:0;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;background-color:var(--cf-theme-color-surface);display:grid;grid-template-columns:minmax(0, 1fr);justify-items:center;gap:1rem;padding:2rem 1rem;text-align:center";

/** The colored strip by which a calendar hangs on the wall. */
export const binding =
  "display:flex;align-items:center;justify-content:space-between;padding:0 0.25rem;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)";

/** An arrow beside the month. It is faint where the calendar ends. */
export function turnStyle(disabled: boolean): string {
  const fade = disabled ? "opacity:0.4;" : "";
  return `${fade}width:3rem;height:3rem;border:0;background:transparent;color:inherit;font-family:inherit;font-size:1.5rem;cursor:pointer`;
}

export const week =
  "display:grid;grid-template-columns:repeat(7, minmax(0, 1fr));gap:0.25rem;padding:0.5rem";
export const weekday =
  "text-align:center;font-size:0.75rem;color:var(--cf-theme-color-text-muted)";

/** One day on the calendar. The first one of a month stands under its weekday. */
export function cell(
  column: number,
  disabled: boolean,
  on: boolean,
  best: boolean,
): string {
  const place = column > 0 ? `grid-column:${column};` : "";
  const look = best
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-weight:700"
    : on
    ? "background-color:var(--cf-theme-color-primary-soft);color:var(--cf-theme-color-text);font-weight:700"
    : "background-color:transparent;color:var(--cf-theme-color-text)";
  const fade = disabled && !on ? "opacity:0.45;" : "";
  return `${place}${fade}${look};display:flex;flex-direction:column;align-items:center;justify-content:center;box-sizing:border-box;min-width:0;height:2.75rem;padding:0;border:0;border-radius:0.5rem;font-family:inherit;font-size:1rem;line-height:1.1;cursor:pointer`;
}

/** A button for one of the three answers, filled when it is chosen. */
export function choice(can: Can, chosen: boolean): string {
  const look = !chosen
    ? "border-color:var(--cf-theme-color-border);background-color:transparent;color:var(--cf-theme-color-text)"
    : can === "yes"
    ? "border-color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-weight:700"
    : can === "maybe"
    ? "border-color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-soft);color:var(--cf-theme-color-text);font-weight:700"
    : "border-color:var(--cf-theme-color-text);background-color:transparent;color:var(--cf-theme-color-text);font-weight:700";
  return `${look};flex:1 1 0;min-width:0;min-height:3rem;padding:0.25rem;border-width:2px;border-style:solid;border-radius:0.625rem;font-family:inherit;font-size:0.9375rem;line-height:1.2;cursor:pointer`;
}

export const leaf =
  "flex:0 0 auto;width:3.5rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;overflow:hidden;text-align:center;background-color:var(--cf-theme-color-background)";
export const leafTop =
  "display:block;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-size:0.75rem;line-height:1.5";

/** What opens something, with enough room for a thumb. */
export const opener = "padding:0.625rem 0;cursor:pointer";

export const field =
  "box-sizing:border-box;width:100%;min-height:2.75rem;padding:0 0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:inherit;font-family:inherit;font-size:1rem";

export const bigLeaf =
  "flex:0 0 auto;width:8rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;overflow:hidden;text-align:center;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);box-shadow:0 2px 8px #0002;font-size:1.0625rem";
export const bigLeafTop =
  "display:block;padding:0.25rem 0;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)";

export const resultCard =
  "display:flex;align-items:flex-start;gap:0.75rem;padding:0.75rem;border:2px solid var(--cf-theme-color-primary);border-radius:0.75rem";
export const exampleCard =
  "flex:1 1 20rem;box-sizing:border-box;min-width:0;align-self:flex-start;display:flex;align-items:flex-start;gap:0.75rem;padding:0.75rem;border:2px dashed var(--cf-theme-color-border);border-radius:0.75rem";
export const setting =
  "display:flex;align-items:center;gap:1rem;color:var(--cf-theme-color-primary)";
