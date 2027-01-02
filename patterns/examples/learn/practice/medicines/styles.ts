/** The look of the page: a day from morning to night beside the doses. */

import type { TimeOfDay } from "./clock.ts";

export const MUTED = "color:var(--cf-theme-color-text-muted)";

/** The sky at this time of day. Its colors are the same in both schemes. */
export function skyStyle(time: TimeOfDay): string {
  const sky = time === "Morning"
    ? "border-radius:1rem 1rem 0 0;background-color:#fbe3c0;color:#4a3210"
    : time === "Noon"
    ? "background-color:#cfe8f7;color:#12384d"
    : time === "Evening"
    ? "background-color:#f3b48f;color:#4d2410"
    : "border-radius:0 0 1rem 1rem;background-color:#2b3266;color:#eef0ff";
  return `display:flex;flex-direction:column;align-items:center;margin:0;padding:0.75rem 0.25rem;font-size:0.8125rem;font-weight:600;${sky}`;
}

export function sky(time: TimeOfDay): string {
  switch (time) {
    case "Morning":
      return "🌅";
    case "Noon":
      return "☀️";
    case "Evening":
      return "🌇";
    case "Bedtime":
      return "🌙";
  }
}

/** One dose. Those that are open now have a colored edge. */
export function doseStyle(taken: boolean, now: boolean): string {
  const edge = now && !taken ? "primary" : "border";
  const fill = taken ? "primary-soft" : "surface";
  return `display:flex;align-items:center;gap:0.75rem;width:100%;min-height:4rem;padding:0.5rem 0.875rem;border:2px solid var(--cf-theme-color-${edge});border-radius:1rem;background-color:var(--cf-theme-color-${fill});color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem;text-align:left;cursor:pointer`;
}

/** The circle in front of a dose, which has a check mark when it is taken. */
export function circleStyle(taken: boolean): string {
  const look = taken
    ? "border:2px solid #1d6b62;background-color:#1d6b62;color:white"
    : "border:2px solid var(--cf-theme-color-text-muted)";
  return `display:grid;place-items:center;flex-shrink:0;box-sizing:border-box;width:1.75rem;height:1.75rem;border-radius:50%;font-weight:700;${look}`;
}

export function choiceStyle(on: boolean): string {
  const look = on
    ? "border:2px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-soft);font-weight:600"
    : "border:2px solid var(--cf-theme-color-border);background-color:transparent";
  return `min-height:2.75rem;padding:0 0.875rem;border-radius:0.75rem;color:inherit;font-family:inherit;font-size:0.9375rem;cursor:pointer;${look}`;
}

export const PAGE =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:2rem 2.5rem;box-sizing:border-box;width:100%;max-width:62rem;margin:0 auto;padding:1.5rem 1rem 3rem;overflow-wrap:anywhere";

export const COLUMN =
  "min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem";

/** The sky at the left, and the doses beside it. */
export const PART_OF_DAY =
  "display:grid;grid-template-columns:5rem minmax(0, 1fr);gap:0.75rem";

export const WARNING =
  "margin:0;padding:0.75rem 1rem;border:1px solid var(--cf-theme-color-warning);border-left:0.5rem solid var(--cf-theme-color-warning);border-radius:0.75rem";

export const NOTICE =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1rem;padding:0.75rem 1rem;border:1px dashed var(--cf-theme-color-border);border-radius:0.75rem";

/** A medicine in the list of what is at home. */
export const ROW =
  "display:grid;grid-template-columns:minmax(0, 1fr);padding-bottom:0.75rem;border-bottom:1px solid var(--cf-theme-color-border)";

export const FIELDS =
  "display:grid;grid-template-columns:repeat(2, minmax(0, 1fr));gap:0.75rem;padding:0.75rem 0";

export const FIELD =
  "box-sizing:border-box;width:100%;min-height:2.75rem;padding:0 0.75rem;border:1px solid var(--cf-theme-color-border);border-radius:0.625rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";

export const LABEL =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;font-size:0.875rem";
