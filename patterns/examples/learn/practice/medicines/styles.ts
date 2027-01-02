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

/** The sun rises, stands high and goes down. Then there is the moon. */
export function skyPath(time: TimeOfDay): string {
  switch (time) {
    case "Morning":
      return "M4 24 H28 M9 24 a7 7 0 0 1 14 0 M16 12 V8 M7 15 L4 12 M25 15 L28 12";
    case "Noon":
      return "M9 16 a7 7 0 1 0 14 0 a7 7 0 1 0 -14 0 M16 5 V2 M16 30 V27 M2 16 H5 M27 16 H30";
    case "Evening":
      return "M4 20 H28 M9 20 a7 7 0 0 1 14 0 M8 25 H24 M12 29 H20";
    case "Bedtime":
      return "M20 5 a11 11 0 1 0 7 17 a9 9 0 0 1 -7 -17 Z";
  }
}

/** One dose. Those that are open now have a colored edge. */
export function doseStyle(taken: boolean, now: boolean): string {
  const edge = now && !taken ? "primary" : "border";
  const fill = taken ? "primary-soft" : "surface";
  return `display:flex;align-items:center;gap:0.75rem;width:100%;min-height:4rem;padding:0.5rem 0.875rem;border:2px solid var(--cf-theme-color-${edge});border-radius:1rem;background-color:var(--cf-theme-color-${fill});color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem;text-align:left;cursor:pointer`;
}

/** The supply as a part of four weeks. */
export function supplyStyle(share: number, low: boolean): string {
  return `height:100%;border-radius:inherit;width:${
    Math.round(share * 100)
  }%;background-color:var(--cf-theme-color-${low ? "warning" : "primary"})`;
}

export function choiceStyle(on: boolean): string {
  const look = on
    ? "border:2px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-soft);font-weight:600"
    : "border:2px solid var(--cf-theme-color-border);background-color:transparent";
  return `min-height:2.75rem;padding:0 0.875rem;border-radius:0.75rem;color:inherit;font-family:inherit;font-size:0.9375rem;cursor:pointer;${look}`;
}

export const TRACK =
  "height:0.5rem;border-radius:0.25rem;overflow:hidden;background-color:var(--cf-theme-color-border)";

export const BOX =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1rem;padding:0.75rem 1rem;border-radius:0.75rem";

export const FIELD =
  "box-sizing:border-box;width:100%;min-height:2.75rem;padding:0 0.75rem;border:1px solid var(--cf-theme-color-border);border-radius:0.625rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";

export const LABEL =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;font-size:0.875rem";
