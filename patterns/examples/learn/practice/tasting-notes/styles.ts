/**
 * The look of the page: a slate from a cheese counter, with the shapes in the
 * yellow of cheese. The slate is dark in both color schemes.
 */

import type { Taste } from "./cheese.ts";

export const pageStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:2rem;box-sizing:border-box;width:100%;max-width:66rem;margin:0 auto;padding:1.5rem 1rem 3rem;overflow-wrap:anywhere";

/** Two columns, or one below the other if the page is narrow. */
export const columnsStyle =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.5rem 2.5rem";
export const columnStyle =
  "flex:1 1 18rem;min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem";

export const slateStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;box-sizing:border-box;padding:0.75rem;border:6px solid #a87846;border-radius:0.75rem;background-color:#26333a;color:#eef2f3";

/**
 * The title with "Change", which stays in its place when the form opens. The
 * second press of a double click meets nothing there. Below the slate it would
 * meet a slider on a phone, and change a taste.
 */
export const slateBarStyle =
  "display:flex;align-items:center;gap:0.75rem;min-height:2.5rem";
export const slateButtonStyle =
  "min-height:2.5rem;padding:0 0.75rem;border:1px solid #9fb0b8;border-radius:0.5rem;background-color:transparent;color:#eef2f3;font-family:inherit;font-size:0.875rem;cursor:pointer";

/** Space for the names of the tastes, above and below the drawing. */
export const chartStyle =
  "position:relative;user-select:none;box-sizing:border-box;width:100%;max-width:21rem;margin:0 auto;padding:1.75rem 0 1.75rem";

/** Each name stands beside the corner of its taste. */
export function tasteStyle(taste: Taste): string {
  const look =
    "position:absolute;display:flex;gap:0.375rem;white-space:nowrap;line-height:1.25;font-size:0.9375rem";
  switch (taste) {
    case "Salty":
      return `${look};left:50%;top:0;transform:translateX(-50%)`;
    case "Creamy":
      return `${look};right:0;top:12%`;
    case "Sharp":
      return `${look};right:8%;bottom:0`;
    case "Nutty":
      return `${look};left:8%;bottom:0`;
    case "Funky":
      return `${look};left:0;top:12%`;
  }
}

export const yellow = "color:#f6c744;font-weight:700";
export const blue = "color:#9ad4ff;font-weight:700";

/** A small slate with one shape on it, for a list. */
export const tileStyle =
  "flex:0 0 auto;display:grid;place-items:center;padding:0.25rem;border-radius:0.5rem;background-color:#26333a";

/**
 * On a phone the large slate is out of sight while somebody presses a cheese in
 * the list. So the drawing of the pressed cheese gets larger in the list too.
 */
export function tileWidth(pressed: boolean): number {
  return pressed ? 156 : 65;
}

export const mutedStyle =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const headStyle =
  "margin:0;font-family:Georgia, serif;font-size:1.375rem;font-weight:400;line-height:1.25";
export const barStyle =
  "display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem 1rem";
export const boardStyle =
  "display:grid;grid-template-columns:repeat(auto-fill, minmax(16rem, 1fr));gap:0.75rem";
export const textStyle = "flex:1 1 8rem;min-width:0;display:grid;gap:0.125rem";

/** A cheese in a list. The chosen one has a frame. */
export function cardStyle(chosen: boolean): string {
  const frame = chosen
    ? "var(--cf-theme-color-primary)"
    : "var(--cf-theme-color-border)";
  return `display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 0.75rem;box-sizing:border-box;width:100%;min-width:0;padding:0.5rem;border:2px solid ${frame};border-radius:0.75rem;background-color:var(--cf-theme-color-surface);color:inherit;font-family:inherit;font-size:1rem;text-align:left;cursor:pointer`;
}

export const fieldStyle =
  "box-sizing:border-box;width:100%;padding:0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:inherit;font-family:inherit;font-size:1rem";
export const formStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem";
export const sliderStyle =
  "display:grid;grid-template-columns:4rem minmax(0, 1fr) 1rem;align-items:center;gap:0.75rem;min-height:2.5rem";
export const submitStyle =
  "min-height:2.75rem;padding:0 1.25rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:1rem;font-weight:600;cursor:pointer";
