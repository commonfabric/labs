/** Chooses the side of a line on which a stop's name stands. */

import { dayNumber } from "./calendar.ts";
import type { Side } from "./geometry.ts";

type Named = { date: string; side: Side };

/** The days that the width of a name covers on the map of the whole year. */
const NAME_DAYS = 26;

/**
 * The first side on which no other name stands close by. The first name of a
 * line stands farther away, because the number of the line is beside the stop.
 */
export function freeSide(date: string, names: Named[]): Side {
  if (names.length === 0) return "high";
  const day = dayNumber(date);
  const sides: Side[] = ["above", "below", "high", "low"];
  return sides.find((side) =>
    !names.some((name) =>
      name.side.startsWith(side) &&
      Math.abs(dayNumber(name.date) - day) < NAME_DAYS
    )
  ) ?? "low";
}

/** The side for the stop `index` of many that are added together. */
export function sideInTurn(index: number): Side {
  const sides: Side[] = ["below", "above", "low", "high"];
  return sides.at(index % sides.length) ?? "below";
}

/** The next place for a name, clockwise and then farther away. */
export function nextSide(side: Side): Side {
  const sides: Side[] = [
    "above",
    "above right",
    "right",
    "below right",
    "below",
    "below left",
    "above left",
    "high",
    "low",
    "none",
  ];
  return sides.at((sides.indexOf(side) + 1) % sides.length) ?? "above";
}
