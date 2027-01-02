/** The look of the day: a sky above each part, and the lines of the plan. */

import type { Part } from "./tasks.ts";

export function skyColor(part: Part): string {
  switch (part) {
    case "Morning":
      return "#ffd2ad";
    case "Afternoon":
      return "#b5dff2";
    case "Evening":
      return "#2f3763";
  }
}

export function groundColor(part: Part): string {
  switch (part) {
    case "Morning":
      return "#8fa86b";
    case "Afternoon":
      return "#6fa35a";
    case "Evening":
      return "#3d5650";
  }
}

/** The sun of the morning and the afternoon, and the moon. */
export function lightColor(part: Part): string {
  switch (part) {
    case "Morning":
      return "#f2793a";
    case "Afternoon":
      return "#ffc62e";
    case "Evening":
      return "#f6efd2";
  }
}

/** How far the sun or the moon is from the left edge of the drawing. */
export function lightX(part: Part): number {
  if (part === "Morning") return 90;
  return part === "Afternoon" ? 150 : 210;
}

/** How far it is from the top. */
export function lightY(part: Part): number {
  return part === "Morning" ? 58 : 26;
}

export function nameStyle(done: boolean): string {
  const look = done
    ? "text-decoration:line-through;color:var(--cf-theme-color-text-muted)"
    : "color:var(--cf-theme-color-text)";
  return `flex:1;min-width:0;overflow-wrap:anywhere;${look}`;
}

export function boxStyle(done: boolean): string {
  const fill = done ? "var(--cf-theme-color-primary)" : "transparent";
  return `flex-shrink:0;box-sizing:border-box;width:1.25rem;height:1.25rem;line-height:1rem;text-align:center;font-size:0.875rem;border:2px solid var(--cf-theme-color-primary);border-radius:0.375rem;background-color:${fill};color:var(--cf-theme-color-primary-foreground)`;
}

/** One column for each part of the day, or one below the other on a phone. */
export const dayStyle =
  "display:grid;grid-template-columns:repeat(auto-fit, minmax(17rem, 1fr));align-items:start;gap:1.5rem 0";

export const headingStyle =
  "display:flex;align-items:baseline;justify-content:space-between;gap:0.5rem;padding:0.75rem 0.75rem 0.25rem";

export const taskStyle =
  "padding:0 0.25rem 0 0;border-bottom:1px solid var(--cf-theme-color-border)";

/**
 * Only the box ticks a task. When a task moves away, the next one comes up under
 * the pointer, and the second press of a double click must not tick it.
 */
export const tickStyle =
  "display:flex;padding:0.75rem;border:0;background-color:transparent;cursor:pointer";

export const choicesStyle =
  "display:flex;flex-wrap:wrap;gap:0.5rem;padding:0 0 0.75rem 2.75rem";

export const mutedStyle =
  "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
