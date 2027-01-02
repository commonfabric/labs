import { cityOf } from "./cities.ts";
import type { Leg } from "./trip.ts";

/** A place on the map, in degrees. North is negative, as in a drawing. */
interface Point {
  x: number;
  y: number;
}

/** The start and the end of a leg on the map. */
interface Way {
  start: Point;
  end: Point;
}

/** The line at 180 degrees, on both sides of three copies of the world. */
export const DATE_LINE = "M-540 -90v180M-180 -90v180M180 -90v180M540 -90v180";

/** The part of the world that the map shows. */
export interface Frame {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * The same longitude, written so that it is at most half the globe away from
 * the one before. From Tokyo at 140, Honolulu is then at 202 and not at -158,
 * and the line to it crosses the Pacific.
 */
function near(lng: number, before: number): number {
  let x = lng;
  while (x - before > 180) x -= 360;
  while (x - before < -180) x += 360;
  return x;
}

/** The legs on the map, each one starting near the end of the one before. */
export function waysOf(legs: readonly Leg[]): Way[] {
  const ways: Way[] = [];
  let x = 0;
  for (const leg of legs) {
    const from = cityOf(leg.from);
    const to = cityOf(leg.to);
    const start: Point = { x: near(from.lng, x), y: -from.lat };
    const end: Point = { x: near(to.lng, start.x), y: -to.lat };
    ways.push({ start, end });
    x = end.x;
  }
  return ways;
}

/** The frame around all ways, twice as wide as it is high. */
export function frameOf(ways: readonly Way[]): Frame {
  const xs = ways.flatMap(({ start, end }) => [start.x, end.x]);
  const ys = ways.flatMap(({ start, end }) => [start.y, end.y]);
  const left = xs.reduce((least, x) => Math.min(least, x), 540);
  const right = xs.reduce((most, x) => Math.max(most, x), -540);
  const top = ys.reduce((least, y) => Math.min(least, y), 90);
  const bottom = ys.reduce((most, y) => Math.max(most, y), -90);
  const width = Math.max(30, 1.5 * (right - left), 4.4 * (bottom - top));
  const height = width / 2;
  return {
    x: (left + right - width) / 2,
    // The lines bend away from the equator, so leave more room on that side.
    y: (top + bottom - height) / 2 - (top + bottom < 0 ? 1 : -1) * height / 10,
    width,
    height,
  };
}

/**
 * How far the drawing of the world moves to be in the middle of the frame. A
 * trip that goes around the world ends 360 degrees away from its start.
 */
export function worldAt(frame: Frame): number {
  return 360 * Math.round((frame.x + frame.width / 2) / 360);
}

/** The lines of the legs. They bend, as the shortest ways on a globe do. */
export function linesOf(ways: readonly Way[]): string {
  return ways.map(({ start, end }) => {
    const x = (start.x + end.x) / 2;
    const y = (start.y + end.y) / 2;
    const bend = (y < 0 ? -1 : 1) * Math.abs(end.x - start.x) / 5;
    return `M${start.x} ${start.y}Q${x} ${
      (y + bend).toFixed(1)
    } ${end.x} ${end.y}`;
  }).join("");
}

/** A dot at each city. A line of no length with round ends is a dot. */
export function dotsOf(ways: readonly Way[]): string {
  return ways.map(({ start, end }) =>
    `M${start.x} ${start.y}h0M${end.x} ${end.y}h0`
  ).join("");
}

/** Puts a name above or below a place on the map. */
function nameAt(place: Point, above: boolean, frame: Frame): string {
  const left = 100 * (place.x - frame.x) / frame.width;
  const top = 100 * (place.y - frame.y) / frame.height;
  const move = above ? "-50%,-1.75rem" : "-50%,0.5rem";
  return `position:absolute;left:${left}%;top:${top}%;transform:translate(${move});padding:0 0.25rem;border-radius:0.25rem;background-color:var(--cf-theme-color-background);white-space:nowrap;font-size:0.8125rem;font-weight:600`;
}

/**
 * The style for the name where a leg starts. Each city has its name once, at
 * the first leg from there. The name is above the city if that leg goes south,
 * so that the line does not run through it.
 */
export function startStyle(
  legs: readonly Leg[],
  ways: readonly Way[],
  i: number,
  frame: Frame,
): string {
  const way = ways[i];
  const first = legs.findIndex(({ from }) => from === legs[i]?.from);
  if (way === undefined || first !== i) return "display:none";
  return nameAt(way.start, way.end.y > way.start.y, frame);
}

/** The style for the name where a leg ends, if no leg goes on from there. */
export function endStyle(
  legs: readonly Leg[],
  ways: readonly Way[],
  i: number,
  frame: Frame,
): string {
  const way = ways[i];
  const goesOn = legs.some(({ from }) => from === legs[i]?.to);
  if (way === undefined || goesOn) return "display:none";
  return nameAt(way.end, false, frame);
}
