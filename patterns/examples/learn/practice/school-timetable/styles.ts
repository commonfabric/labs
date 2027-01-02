/** The look of the page: a chalkboard, and a timetable in crayon colors. */

export const MUTED = "color:var(--cf-theme-color-text-muted)";

/** A crayon color. They are all light, so dark text fits on each one. */
export function crayon(color: number): string {
  const colors =
    "#ffd24d #8fd0f5 #a6dd7b #f7a6c4 #ffab66 #c6b0f5 #7fdcc6 #e6c49a #b9c7d6 #f28b82";
  return colors.split(" ")[color] ?? "#b9c7d6";
}

const CELL =
  "display:flex;flex-direction:column;align-items:center;justify-content:center;gap:0.125rem;box-sizing:border-box;width:100%;min-width:0;min-height:3.5rem;padding:0;border-radius:0.5rem;font-family:inherit;font-size:0.6875rem;font-weight:600;line-height:1.15;text-align:center;overflow-wrap:anywhere;cursor:pointer";

/** One lesson. A change for this date only has a dashed frame. */
export function cellStyle(
  color: number | undefined,
  changed: boolean,
  marked: boolean,
): string {
  const fill = color === undefined
    ? "background-color:transparent;color:var(--cf-theme-color-text-muted)"
    : `background-color:${crayon(color)};color:#1f1a14`;
  // The second pixel is a shadow, or a long name has no room on a small phone.
  const frame = marked
    ? "1px solid var(--cf-theme-color-text);box-shadow:inset 0 0 0 1px var(--cf-theme-color-text)"
    : changed
    ? "2px dashed var(--cf-theme-color-text)"
    : color === undefined
    ? "1px dashed var(--cf-theme-color-border)"
    : "1px solid transparent";
  return `${CELL};${fill};border:${frame}`;
}

/** The name of a day above its lessons. */
export function dayStyle(today: boolean, marked: boolean): string {
  const fill = today
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : "background-color:transparent;color:inherit";
  const frame = marked
    ? "3px solid var(--cf-theme-color-text)"
    : "3px solid transparent";
  return `display:grid;justify-items:center;box-sizing:border-box;width:100%;min-width:0;min-height:3rem;padding:0.125rem 0;border:${frame};border-radius:0.5rem;font-family:inherit;font-size:0.8125rem;line-height:1.2;cursor:pointer;${fill}`;
}

/** The time at the left, and five days. */
export const LINE =
  "display:grid;grid-template-columns:2.25rem repeat(5, minmax(0, 1fr));align-items:stretch;gap:0.1875rem";

export const TIME =
  "display:flex;flex-direction:column;justify-content:center;white-space:nowrap;font-size:0.6875rem;font-variant-numeric:tabular-nums;color:var(--cf-theme-color-text-muted)";

/** A subject to choose. */
export function chipStyle(color: number, on: boolean): string {
  return `${CHIP};background-color:${
    crayon(color)
  };color:#1f1a14;border:3px solid ${
    on ? "var(--cf-theme-color-primary)" : "transparent"
  }`;
}

export function freeChipStyle(on: boolean): string {
  return `${CHIP};background-color:transparent;color:inherit;border:${
    on
      ? "3px solid var(--cf-theme-color-primary)"
      : "3px dashed var(--cf-theme-color-border)"
  }`;
}

const CHIP =
  "min-height:2.75rem;padding:0 0.75rem;border-radius:0.625rem;font-family:inherit;font-size:0.9375rem;font-weight:600;cursor:pointer;overflow-wrap:anywhere";

/** One of two choices beside each other. */
export function choiceStyle(on: boolean): string {
  const look = on
    ? "border:2px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-soft);font-weight:600"
    : "border:2px solid var(--cf-theme-color-border);background-color:transparent";
  return `min-height:2.75rem;padding:0 0.875rem;border-radius:0.625rem;color:inherit;font-family:inherit;font-size:0.9375rem;cursor:pointer;${look}`;
}

export function boxStyle(done: boolean): string {
  const look = done
    ? "border:2px solid #2f6b4f;background-color:#2f6b4f;color:white"
    : "border:2px solid var(--cf-theme-color-text-muted)";
  return `display:grid;place-items:center;flex-shrink:0;box-sizing:border-box;width:1.5rem;height:1.5rem;border-radius:0.375rem;font-weight:700;${look}`;
}

export function thingStyle(done: boolean): string {
  const look = done
    ? "text-decoration:line-through;color:var(--cf-theme-color-text-muted)"
    : "color:var(--cf-theme-color-text)";
  return `display:flex;align-items:center;gap:0.75rem;flex:1;min-width:0;min-height:2.75rem;padding:0.25rem 0;border:0;background-color:transparent;font-family:inherit;font-size:1rem;text-align:left;cursor:pointer;${look}`;
}

export const PAGE =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1.25rem;box-sizing:border-box;width:100%;max-width:66rem;margin:0 auto;padding:1rem 0.25rem 3rem;overflow-wrap:anywhere";

export const COLUMNS =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.5rem 2rem";

export const PART =
  "min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem";

/** The board looks the same in the light and the dark scheme. */
export const BOARD =
  "display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem 1.5rem;padding:1rem;border:0.5rem solid #b98a55;border-radius:0.75rem;background-color:#28503f;color:#f4f1e6";

export const NOTICE =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem 1rem;padding:0.5rem 1rem;border:1px dashed var(--cf-theme-color-border);border-radius:0.75rem";

export const CARD =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem;padding:1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;background-color:var(--cf-theme-color-surface)";

export const ROW = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";

export const FIELD =
  "box-sizing:border-box;min-width:0;min-height:2.75rem;padding:0 0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";

/** When a lesson begins and ends. */
export const TIMES =
  "display:grid;grid-template-columns:minmax(0, 1fr) auto minmax(0, 1fr);align-items:center;gap:0.5rem;max-width:20rem";

export const LABEL =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;font-size:0.875rem";

export const HEADING = "margin:0;font-size:1.125rem";

export const THING_LINE =
  "display:flex;align-items:center;gap:0.5rem;min-height:2.5rem;border-bottom:1px solid var(--cf-theme-color-border)";

/** A change that is still to come. A press opens it. */
export const changeStyle =
  "display:flex;flex-wrap:wrap;gap:0 1rem;width:100%;min-height:2.75rem;align-items:center;padding:0.25rem 0;border:0;border-bottom:1px solid var(--cf-theme-color-border);border-radius:0;background-color:transparent;color:inherit;font-family:inherit;font-size:1rem;text-align:left;cursor:pointer";

/** The right end of a line in the list for the bag. */
export const RIGHT =
  "display:flex;justify-content:flex-end;width:6.5rem;text-align:right;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
