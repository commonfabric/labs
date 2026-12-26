/**
 * Where everything stands in the drawing of the family. Time runs upward. Every
 * plant has a lane of its own, and its shoot leaves the mother's stem in the
 * month in which the cutting was taken.
 */

import { inWords, yearsOf } from "./dates.ts";
import {
  bloomsOf,
  endedOf,
  levelOf,
  MOST,
  nameOf,
  pathOf,
  relation,
  rows,
  startedOf,
  townOf,
} from "./record.ts";

/** The height between the first plant's soil and today, in pixels. */
const TALL = 430;

/** The space under the soil line, for the pot. */
const FOOT = 71;

/**
 * A text by which plants sort into the order of the drawing: every plant comes
 * directly before its own branch, and newer cuttings come before older ones, so
 * no shoot crosses an older stem. The branch of the first plant that leads to
 * `mine` comes first, because it grows to the left alone.
 */
function order(path: string, mine: string): string {
  return path.split("").map((digit, n) =>
    n === 0 && digit === mine.slice(0, 1) ? "0" : `${9 - Number(digit)}`
  ).join("");
}

/** The lane of the plant with that number, counted from the left. */
function lane(n: number, left: number): number {
  return n > left ? n : left - n;
}

/**
 * The records that the drawing shows. If there are more than `MOST`, the plants
 * from the first one to `mine` go before the others.
 */
function drawn(text: string, mine: string): string[] {
  const all = rows(text);
  if (all.length <= MOST) return all;
  const line = all.filter((r) => mine.startsWith(pathOf(r)));
  const others = all.filter((r) => !mine.startsWith(pathOf(r)));
  return [...line, ...others].slice(0, MOST);
}

/**
 * Sorts the records for the drawing, which shows `MOST` of them. Four fields
 * follow each record: the plant's lane, its mother's lane, the number of lanes,
 * and the month in which the first plant was bought.
 */
export function layout(text: string, mine: string): string {
  const sorted = drawn(text, mine)
    .map((r) => ({ r, path: pathOf(r), key: order(pathOf(r), mine) }))
    .toSorted((a, b) => a.key < b.key ? -1 : 1);
  const left = mine === ""
    ? 0
    : sorted.filter(({ path }) => path.slice(0, 1) === mine.slice(0, 1)).length;
  const end = `${`${sorted.length}`.padEnd(2)}${startedOf(text)}`;
  return sorted.map(({ r, path }, n) => {
    const mother = sorted.findIndex((x) => x.path === path.slice(0, -1));
    return `${r}${`${lane(n, left)}`.padEnd(2)}${
      `${lane(Math.max(0, mother), left)}`.padEnd(2)
    }${end}`;
  }).join("\n");
}
function laneOf(r: string): number {
  return Number(r.slice(212, 214).trimEnd());
}
function motherLaneOf(r: string): number {
  return Number(r.slice(214, 216).trimEnd());
}
function lanesOf(r: string): number {
  return Number(r.slice(216, 218).trimEnd());
}
export function firstOf(r: string): string {
  return r.slice(218, 224);
}

/** The height at which a month stands. Late years get more room. */
export function heightOf(first: string, month: string, now: string): number {
  const from = yearsOf(first);
  const to = yearsOf(now);
  if (to <= from) return FOOT;
  const part = Math.min(1, Math.max(0, (yearsOf(month) - from) / (to - from)));
  return FOOT + Math.round(TALL * (0.35 * part + 0.65 * part * part));
}

/** The middle of a lane, in percent of the width. */
function across(at: number, lanes: number): number {
  return Math.round((at + 0.5) / lanes * 10000) / 100;
}

/** Leaves of neighbors stand at different heights. */
function top(r: string, now: string): number {
  const ended = endedOf(r);
  return heightOf(firstOf(r), ended === "" ? now : ended, now) + 10 +
    (laneOf(r) % 3) * 30;
}

/** Light for the line of `mine`, brown for dead plants. */
function color(r: string, mine: string): string {
  if (endedOf(r) !== "") return "#a98a62";
  const path = pathOf(r);
  return mine.slice(0, path.length) === path ? "#e6f0a6" : "#64977f";
}

export function plateStyle(r: string): string {
  return `position:relative;height:${FOOT + TALL + 190}px;min-width:${
    lanesOf(r) * 80
  }px`;
}

export function yearStyle(first: string, year: number, now: string): string {
  return `position:absolute;left:0;right:0;bottom:${
    heightOf(first, `${year}01`, now)
  }px;border-bottom:1px dashed #3d6b5c;color:#a9c9ba;font-size:15px;line-height:1.3`;
}

export function stemStyle(r: string, now: string, mine: string): string {
  const from = heightOf(firstOf(r), startedOf(r), now) +
    (pathOf(r) === "" ? 0 : 22);
  return `position:absolute;left:calc(${
    across(laneOf(r), lanesOf(r))
  }% - 2px);width:4px;bottom:${from}px;height:${
    Math.max(0, top(r, now) - from)
  }px;background:${color(r, mine)}`;
}

/** The curve from the mother's stem to the plant's own lane. */
export function shootStyle(r: string, now: string, mine: string): string {
  const from = across(motherLaneOf(r), lanesOf(r));
  const to = across(laneOf(r), lanesOf(r));
  const line = `4px solid ${color(r, mine)}`;
  return `position:absolute;box-sizing:border-box;height:24px;bottom:${
    heightOf(firstOf(r), startedOf(r), now)
  }px;border-bottom:${line};` + (to > from
    ? `left:${from}%;width:calc(${
      Math.round((to - from) * 100) / 100
    }% + 2px);border-right:${line};border-radius:0 0 24px 0`
    : `left:calc(${to}% - 2px);width:calc(${
      Math.round((from - to) * 100) / 100
    }% + 2px);border-left:${line};border-radius:0 0 0 24px`);
}

export function tipStyle(r: string, now: string, chosen: string): string {
  return `position:absolute;z-index:1;left:calc(${
    across(laneOf(r), lanesOf(r))
  }% - 47px);width:94px;bottom:${
    top(r, now) - 6
  }px;padding:4px 0 0;border:0 solid #f5e9ea;border-radius:10px;background:${
    pathOf(r) === chosen ? "#2c5e4f" : "transparent"
  };color:#f1f6ee;font-family:inherit;font-size:15px;line-height:1.15;text-align:center;cursor:pointer`;
}

export function potStyle(r: string): string {
  return `position:absolute;left:calc(${
    across(laneOf(r), lanesOf(r))
  }% - 95px);width:190px;bottom:0;height:${FOOT + 8}px;overflow:hidden`;
}

/** Which picture ends a shoot: 0 bare, 1 dry, 2 young, 3 full, 4 in flower. */
export function tipOf(r: string, now: string): number {
  if (endedOf(r) !== "") return 1;
  if (levelOf(r) === 0) return 0;
  if (bloomsOf(r)) return 4;
  return yearsOf(now) - yearsOf(startedOf(r)) < 7 ? 2 : 3;
}

/** What a plant looks like: 0 dead, 1 a cutting, 2 young, 3 old. */
export function form(started: string, ended: string, now: string): number {
  if (ended !== "") return 0;
  const age = yearsOf(now) - yearsOf(started);
  return age < 1.5 ? 1 : age < 7 ? 2 : 3;
}

/** The first word, or two after a title such as "Mrs.". */
export function short(name: string): string {
  const words = name.split(" ");
  const one = words.at(0) ?? "";
  return one.endsWith(".") && words.length > 1
    ? `${one} ${words.at(1) ?? ""}`
    : one;
}

/** Such as "Tom’s". */
export function owned(name: string): string {
  return `${name}${name.endsWith("s") ? "’" : "’s"}`;
}

/** Such as "Tom’s plant" or "a plant in Bath". */
export function called(r: string): string {
  const name = nameOf(r);
  if (name !== "") return `${owned(short(name))} plant`;
  const town = townOf(r);
  return town !== "" ? `a plant in ${town}` : "a plant that shows nothing";
}

/** What a screen reader says about one end of the drawing. */
export function spoken(r: string, mine: string): string {
  const name = nameOf(r);
  const town = townOf(r);
  const who = name === "" ? "A plant" : name;
  return `${who}${town === "" ? "" : ` in ${town}`}, ${
    relation(mine, pathOf(r))
  }, since ${inWords(startedOf(r))}${endedOf(r) === "" ? "" : ", dead"}`;
}

/** Names the ancestors in `line`, from the mother back to the first plant. */
export function descent(line: string): string {
  const count = rows(line).length;
  return count === 0
    ? "The first plant of the family."
    : `${
      rows(line).toReversed().map((r, n) =>
        n === 0
          ? `A cutting of ${called(r)}`
          : n === 1
          ? `, which is a cutting of ${called(r)}`
          : `, and that one of ${called(r)}`
      ).join("")
    }.`;
}

/** The first step to another plant: -1 for the mother, else a cutting. */
export function step(mine: string, other: string): number {
  if (other === mine) return 0;
  if (other.slice(0, mine.length) !== mine) return -1;
  return Number(other.slice(mine.length, mine.length + 1));
}
