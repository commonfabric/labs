/**
 * Where lines and stops go on the map.
 *
 * Time runs from left to right in percent of the map's width, so the map
 * stretches with its container. Height is in pixels, in levels of one track.
 * A line changes level on a 45 degree track, which is as wide as it is high in
 * pixels at every map width.
 */

import { daysBefore, yearOf } from "./calendar.ts";

/** Pixels from one level to the next. Two tracks a level apart touch. */
export const LEVEL = 12;

/** Pixels above level 0, which hold the months. */
export const HEAD = 44;

/** The narrowest width at which one year is drawn. */
export const YEAR_WIDTH = 1300;

/** Pixels a 45 degree track needs besides its height, for its two curves. */
const CURVES = 20;

/** Pixels of straight track between a curve and the stop next to it. */
const LEAD = 5;

/** Percent of the width before January 1 of the first year. */
const MARGIN = 4.6;

/** Percent of the width of one day: 91 percent for 365.25 days. */
export const DAY = 0.2491444;

/** A place on the map: percent from the left, pixels from the top. */
export type Place = { x: number; y: number };

/** Percent from the left edge of `year`. The year after it starts at 100. */
export function across(date: string, year: number): number {
  return (yearOf(date) - year) * 100 + MARGIN + daysBefore(date) * DAY;
}

export function down(level: number): number {
  return HEAD + level * LEVEL;
}

/** The track between two stops, as the styles of its parts. */
export type Track = {
  /** `step` turns at right angles where a 45 degree track has no room. */
  shape: "none" | "straight" | "falling" | "rising" | "step";
  /** The straight track that leaves the first stop. */
  leaving: string;
  /** The box around a 45 degree track or a step. */
  turn: string;
  /** The size of each half of a 45 degree track. */
  half: string;
  /** The straight track that reaches the second stop. */
  arriving: string;
};

/** A straight track `width` wide from `left` at height `y`. */
export function bar(left: string, width: string, y: number): string {
  return `position:absolute;left:${left};top:${y - 5}px;width:${width};` +
    `height:10px`;
}

export function percent(x: number): string {
  return `${x.toFixed(3)}%`;
}

/**
 * The track from one stop to the next. It turns right after the first stop
 * when `early`, and otherwise right before the second.
 */
export function track(from: Place, to: Place, early: boolean): Track {
  const width = to.x - from.x;
  const height = Math.abs(to.y - from.y);
  if (height === 0) {
    return {
      shape: "straight",
      leaving: bar(percent(from.x), percent(width), from.y),
      turn: "",
      half: "",
      arriving: "",
    };
  }
  const top = Math.min(from.y, to.y);
  const turning = height + CURVES;
  if (width / 100 * YEAR_WIDTH < turning + 2 * LEAD) {
    return {
      shape: "step",
      leaving: bar(percent(from.x), percent(width / 2), from.y),
      turn: `position:absolute;left:calc(${
        percent(from.x + width / 2)
      } - 5px);top:${top - 5}px;width:10px;height:${
        height + 10
      }px;border-radius:5px`,
      half: "",
      arriving: bar(percent(from.x + width / 2), percent(width / 2), to.y),
    };
  }
  // Each side overlaps the curve by a pixel, so that no seam shows.
  const left = early
    ? `calc(${percent(from.x)} + ${LEAD}px)`
    : `calc(${percent(to.x)} - ${turning + LEAD}px)`;
  return {
    shape: to.y > from.y ? "falling" : "rising",
    leaving: bar(
      percent(from.x),
      early
        ? `${LEAD + 1}px`
        : `calc(${percent(width)} - ${turning + LEAD - 1}px)`,
      from.y,
    ),
    turn: `position:absolute;left:${left};top:${
      top - 10
    }px;width:${turning}px;height:${height + 20}px`,
    half: `width:${turning / 2 + 1}px;height:${height / 2 + 20}px`,
    arriving: early
      ? bar(
        `calc(${percent(from.x)} + ${turning + LEAD - 1}px)`,
        `calc(${percent(width)} - ${turning + LEAD - 1}px)`,
        to.y,
      )
      : bar(`calc(${percent(to.x)} - ${LEAD + 1}px)`, `${LEAD + 1}px`, to.y),
  };
}

/** Where a stop's name stands. A left or right name runs away from the stop. */
export type Side =
  | "above"
  | "above left"
  | "above right"
  | "below"
  | "below left"
  | "below right"
  | "high"
  | "low"
  | "right"
  | "none";

/** Where the other line of an interchange runs. */
export type Meets = "none" | "above" | "below";

/** Pixels from the middle of the track to the near edge of a name. */
function clearance(side: Side): number {
  return side === "high" || side === "low" ? 37 : 9;
}

export function isAbove(side: Side): boolean {
  return side === "above" || side === "above left" || side === "above right" ||
    side === "high";
}

/** The widths a station takes from the strip around it. */
const WIDTHS = "--wide:inherit;--half:inherit";

/**
 * The box of a stop's name, `height` being the map's. Its width is `--wide`,
 * and `--half` is half of that. A map sets both on its strip, so that a closer
 * view can make room for longer names. `markBox()` puts the stop itself outside
 * this box, which would otherwise cover the stops beside it.
 */
export function stopBox(at: Place, side: Side, height: number): string {
  if (side === "right") {
    return `--wide:inherit;position:absolute;left:calc(${
      percent(at.x)
    } - 8px);width:calc(var(--wide) + 22px);top:${
      at.y - 20
    }px;height:40px;padding:0 0 0 22px;text-align:left;display:flex;` +
      "flex-direction:column;justify-content:center;align-items:flex-start;" +
      "z-index:3";
  }
  const reach = clearance(side);
  const left = side === "above left" || side === "below left"
    ? "var(--wide) + 8px"
    : side === "above right" || side === "below right"
    ? "8px"
    : "var(--half)";
  const align = side === "above left" || side === "below left"
    ? "right"
    : side === "above right" || side === "below right"
    ? "left"
    : "center";
  const vertical = isAbove(side)
    ? `bottom:${height - at.y + reach}px`
    : `top:${at.y + reach}px`;
  // A name far from its track stays behind the names it passes.
  const layer = side === "high" || side === "low" ? 2 : 3;
  return `${WIDTHS};position:absolute;left:calc(${
    percent(at.x)
  } - ${left});width:var(--wide);${vertical};padding:0;text-align:${align};` +
    `z-index:${layer}`;
}

/** Where the center of a stop is across its box. */
function center(side: Side): string {
  return side === "above left" || side === "below left"
    ? "var(--wide) - 8px"
    : side === "above right" || side === "below right" || side === "right"
    ? "8px"
    : "var(--half)";
}

/** The mark of a stop, placed from its box. An interchange covers both lines. */
export function markBox(side: Side, meets: Meets): string {
  const size = meets === "none" ? 8 : 16;
  const edge = isAbove(side) ? "bottom" : "top";
  // The other line can run on the far side of this one, or toward the name.
  const past = meets === (isAbove(side) ? "below" : "above") ? LEVEL : 0;
  const middle = side === "right" ? 20 : -clearance(side);
  return `${WIDTHS};position:absolute;left:calc(${center(side)} - ${
    size / 2
  }px);${edge}:${middle - size / 2 - past}px;width:${size}px;height:${
    meets === "none" ? size : size + LEVEL
  }px;box-sizing:border-box;border-radius:${
    size / 2
  }px;background-color:#ffffff;border:${
    meets === "none" ? "0" : "3px"
  } solid #14213d`;
}

/** The thin line from a stop to a name that stands far from it. */
export function leaderBox(side: Side): string {
  return side === "high" || side === "low"
    ? `${WIDTHS};position:absolute;left:var(--half);${
      side === "high" ? "bottom" : "top"
    }:-31px;width:1px;height:29px;background-color:#8d99aa`
    : "display:none";
}
