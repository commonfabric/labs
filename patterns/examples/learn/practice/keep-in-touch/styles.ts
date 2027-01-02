/** The look of the circles, and of the card beside them. */

import type { Standing } from "./friends.ts";

/**
 * How far a friend is from the middle, in percent of the way to the edge. After
 * a call it is 40. At 70 is the ring, and who is late drifts on, up to 88. Who is
 * not due stays below 60, because a dot is wide and would touch the ring.
 */
function distance(share: number): number {
  return share < 1 ? 40 + 20 * share : 70 + 18 * Math.min(1, share - 1);
}

/** The direction of a friend. Around the top, the ring has its text. */
function angle(place: number, count: number): number {
  return Math.round(310 * (place + 0.5) / count) - 65;
}

/** With more friends, the dots are smaller, and only some have their names. */
function isCrowded(count: number): boolean {
  return count > 10;
}

export function showsName(
  count: number,
  kind: Standing["kind"],
  selected: boolean,
): boolean {
  return !isCrowded(count) || selected || kind === "due";
}

/**
 * A line from the middle to the edge. It has no height, so it covers nothing.
 * Where dots overlap, the selected one and those who are due are on top.
 */
export function spokeStyle(
  place: number,
  count: number,
  kind: Standing["kind"],
  selected: boolean,
): string {
  const layer = selected ? 2 : kind === "due" ? 1 : 0;
  return `z-index:${layer};position:absolute;left:50%;top:50%;width:50%;height:0;transform-origin:left top;transform:rotate(${
    angle(place, count)
  }deg)`;
}

/**
 * The button on the spoke. It turns back, so that its text is level. After a
 * call it moves to the middle.
 */
export function friendStyle(
  place: number,
  count: number,
  share: number,
): string {
  const half = isCrowded(count) ? 0.875 : 1.125;
  return `position:absolute;top:0;left:${
    distance(share)
  }%;transform-origin:50% ${half}rem;transform:translate(-50%, -${half}rem) rotate(${-angle(
    place,
    count,
  )}deg);transition:left 0.8s;display:grid;justify-items:center;gap:0.125rem;padding:0;border:0;background:transparent;color:inherit;font-family:inherit;font-size:0.75rem;line-height:1.2;white-space:nowrap;cursor:pointer`;
}

/** Filled when due, dashed when put off. */
export function dotStyle(
  kind: Standing["kind"],
  selected: boolean,
  count: number,
): string {
  const look = kind === "due"
    ? "border:2px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : kind === "put off"
    ? "border:2px dashed var(--cf-theme-color-text-muted);background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text-muted)"
    : "border:2px solid var(--cf-theme-color-primary);background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text)";
  const size = isCrowded(count) ? 1.75 : 2.25;
  const ring = selected
    ? ";box-shadow:0 0 0 4px var(--cf-theme-color-text)"
    : "";
  return `display:grid;place-items:center;box-sizing:border-box;width:${size}rem;height:${size}rem;border-radius:50%;font-size:0.75rem;font-weight:700;${look}${ring}`;
}

/** The first letters of a text. `slice` on the text could cut an emoji apart. */
function start(text: string, count: number): string {
  return [...text].slice(0, count).join("");
}

/** Such as "GE" for Grandpa Emil, and "Ma" for Mara. */
export function initials(name: string): string {
  const [first = "", second] = name.split(" ");
  return second === undefined
    ? start(first, 2)
    : `${start(first, 1)}${start(second, 1)}`;
}

/**
 * The card has the whole name. Among many friends on a phone, a long one would
 * cover the dot of somebody else, which nobody could press then.
 */
export function shortName(name: string, count: number): string {
  const most = isCrowded(count) ? 5 : 12;
  return name.length > most ? `${start(name, most - 1).trim()}…` : name;
}

/** The name stands on a light strip, because the ring can run behind it. */
export const nameStyle =
  "padding:0 0.25rem;border-radius:0.5rem;background-color:var(--cf-theme-color-surface)";

export const pageStyle =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:1.5rem 3rem;box-sizing:border-box;width:100%;max-width:66rem;margin:0 auto;padding:1.5rem 1rem;overflow-wrap:anywhere";
export const columnStyle =
  "min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem";
export const circleStyle =
  "position:relative;width:100%;max-width:34rem;margin:0 auto;aspect-ratio:1/1";
export const youStyle =
  "position:absolute;left:50%;top:50%;transform:translate(-50%, -50%);font-weight:700";
export const ringTextStyle =
  "position:absolute;left:50%;top:15%;transform:translate(-50%, -50%);padding:0 0.5rem;border-radius:1rem;background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-primary);font-size:0.75rem;white-space:nowrap";
export const cardStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:1rem;background-color:var(--cf-theme-color-surface)";
export const quoteStyle =
  "margin:0;font-size:1.25rem;line-height:1.4;white-space:pre-line";
export const rowStyle =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const sidesStyle =
  "display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem";
export const labelStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const fieldStyle =
  "box-sizing:border-box;width:100%;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";
export const mutedStyle = "margin:0;color:var(--cf-theme-color-text-muted)";
