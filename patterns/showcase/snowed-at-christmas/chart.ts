/**
 * Draws a winter as one element. The element is the winter's first cell, and
 * each further week is a shadow of it, so 66 elements show 3,432 cells.
 *
 * A cell is four characters of a monospaced font wide. The numbers in the close
 * view are plain text in the same font, so every number falls into its cell.
 */

import { CHRISTMAS, FIRST } from "./calendar.ts";

/** Twelve colors from the coldest week to the warmest. */
const SCALE =
  "#0a2350#12407f#1f62ab#4589c4#83b3d8#bed8e8#f3ecdc#f8d3a0#f3a96c#e2744a#c44232#8f1722";

/** Five whites for weeks that are still hidden. */
const SNOW = "#ffffff#f8fbfd#f3f8fb#fcfdfe#edf4f9";

/** The gray of a week that three people have called wrong. */
const STRUCK = "#aeb6bf";

/** The font of the chart. */
const FONT = "font-family:ui-monospace,Menlo,Consolas,monospace;";

/** The color of a temperature. */
export function colorOf(temperature: number): string {
  const at = shade(temperature) * 7;
  return SCALE.slice(at, at + 7);
}

/** The position of a temperature among the twelve colors. */
function shade(temperature: number): number {
  return Math.max(0, Math.min(11, Math.floor((temperature + 12) / 2.8)));
}

/** The white of a hidden week. It depends on the place and nothing else. */
function snowAt(start: number, week: number): string {
  const mixed = start * 73 + week * 179 +
    (start * start % 101) * (week * week % 97 + 1);
  const at = mixed % 251 % 5 * 7;
  return SNOW.slice(at, at + 7);
}

/** The color for a remembered week, or a pale one without a warmth. */
export function memoryColor(warmth: number): string {
  return warmth < 0
    ? "#dbe6ee"
    : colorOf(warmth * 6 - 11 + (warmth === 5 ? 2 : 0));
}

/** Characters that `covers` and `colors` use for each week. */
const CELL = 16;

/** Characters that `figures` uses for each week. */
const FIGURE = 4;

/** One week's shadow, always of the same length. */
function cell(week: number, color: string): string {
  return `${week === 0 ? " " : ","}${
    `${week * 4 + 4}`.padStart(3)
  }ch 0 ${color}`;
}

/** The shadows of a winter whose weeks are all hidden. */
export function covers(start: number, weeks: number): string {
  return ".".repeat(weeks).split("")
    .map((_, week) => cell(week, snowAt(start, week))).join("");
}

/** The shadows of a winter whose weeks are all open. */
export function colors(temps: number[]): string {
  return temps.map((temperature, week) => cell(week, colorOf(temperature)))
    .join("");
}

/** Whether a temperature's color needs dark ink. */
function light(temperature: number): boolean {
  const step = shade(temperature);
  return step >= 4 && step <= 8;
}

/** A temperature as it is written into a cell of the close view. */
export function figure(temperature: number): string {
  return `${Math.round(temperature)}`.replace("-", "−");
}

/**
 * The temperatures of a winter as text, either the ones in dark ink or the ones
 * in light ink.
 */
export function figures(temps: number[], dark: boolean): string {
  return temps.map((temperature) =>
    light(temperature) !== dark
      ? "    "
      : figure(temperature).padStart(3).padEnd(FIGURE)
  ).join("");
}

/**
 * A winter as a person sees it who answered about all winters. That answer
 * opened the first `winters` weeks of the book, and `first` is the place of the
 * winter's first week. Without the answer, the winter is hidden.
 */
export function upTo(
  hidden: string,
  shown: string,
  first: number,
  weeks: number,
  winters: number,
): string {
  if (winters <= first) return hidden;
  if (winters >= first + weeks) return shown;
  const cut = (winters - first) * CELL;
  return shown.slice(0, cut) + hidden.slice(cut);
}

/** The figures of such a winter. */
export function figuresUpTo(
  shown: string,
  first: number,
  winters: number,
): string {
  return winters <= first ? "" : shown.slice(0, (winters - first) * FIGURE);
}

/** The size of a cell, without the space to its neighbors. */
function size(closer: boolean): string {
  return closer
    ? "width:calc(4ch - 2px);height:28px;"
    : "width:calc(4ch - 1px);height:calc(0.3vw + 4.9px);";
}

/**
 * The style that paints a winter from the shadows of its weeks. The element
 * itself is one cell before the first week and has no color. With `wave`, new
 * colors run through the chart from the first winter to the last. Without it, a
 * change of the view would run through the chart too, since it moves the
 * shadows.
 */
export function paint(
  start: number,
  cells: string,
  closer: boolean,
  wave: boolean,
): string {
  return "position:absolute;left:-4ch;top:0;" + size(closer) +
    (wave
      ? `transition:box-shadow 900ms ease ${(start - FIRST) * 22}ms;`
      : "") +
    `box-shadow:${cells}`;
}

/** The text in a cell of the close view. */
function text(temperature: number): string {
  return "font-family:ui-monospace,Menlo,Consolas,monospace;line-height:28px;" +
    `text-align:center;color:${light(temperature) ? "#14233a" : "#ffffff"};`;
}

/**
 * The cell of Christmas in one winter. It appears when a person's answer about
 * all Christmases opens it, from the first winter to the last.
 */
export function festiveStyle(
  start: number,
  temperature: number,
  shown: boolean,
  closer: boolean,
): string {
  return `position:absolute;left:${CHRISTMAS * 4}ch;top:0;` + size(closer) +
    text(temperature) + `background-color:${colorOf(temperature)};` +
    `transition:opacity 900ms ease ${(start - FIRST) * 22}ms;opacity:${
      shown ? 1 : 0
    }`;
}

/** The cell of a week that a memory opened. */
export function openStyle(
  start: number,
  week: number,
  temperature: number,
  closer: boolean,
): string {
  return `position:absolute;left:${week * 4}ch;` +
    `top:calc(${row(closer)} * ${start - FIRST});` + size(closer) +
    text(temperature) + `background-color:${colorOf(temperature)}`;
}

/** The gray cell of a week whose reading no longer counts. */
export function strikeStyle(
  start: number,
  week: number,
  closer: boolean,
): string {
  return openStyle(start, week, 8, closer) + `;background-color:${STRUCK}`;
}

/** The text over the cells of a winter. */
export function numberStyle(dark: boolean): string {
  return FONT + "position:absolute;left:0;top:0;white-space:pre;" +
    `line-height:28px;color:${dark ? "#14233a" : "#ffffff"}`;
}

/** The height of a winter. */
function row(closer: boolean): string {
  return closer ? "30px" : "(0.3vw + 5.9px)";
}

/** The space around the chart for the names of winters and months. */
export const CHART_SPACE =
  "padding:38px calc(3.2vw + 6px) 0 calc(1.6vw + 20px);box-sizing:border-box";

/** The window through which the chart is seen. */
export function windowStyle(closer: boolean): string {
  return `${FONT}position:relative;width:208ch;` +
    "font-size:calc(0.3542vw + 1.126px);" +
    "height:calc((0.3vw + 5.9px) * 66);" +
    (closer
      ? "overflow:hidden;border-radius:8px;background-color:#c5d1dc"
      : "overflow:visible");
}

/** The sheet with all winters. The close view centers the week in view. */
export function sheetStyle(
  closer: boolean,
  start: number,
  week: number,
): string {
  return `${FONT}position:absolute;line-height:1;` +
    "transition:left 350ms ease,top 350ms ease;" +
    (closer
      ? `font-size:17px;left:calc(50% - ${week * 4 + 2}ch);` +
        `top:calc(50% - ${(start - FIRST) * 30 + 15}px)`
      : "font-size:calc(0.3542vw + 1.126px);left:0;top:0");
}

/** The place of one winter on the sheet. */
export function rowStyle(closer: boolean): string {
  return `position:relative;width:208ch;height:${
    closer ? "30px" : "calc(0.3vw + 5.9px)"
  }`;
}

/** The part of the chart that takes clicks on one winter. */
export function hitRowStyle(closer: boolean, start: number): string {
  return "position:absolute;left:0;width:208ch;display:flex;z-index:1;" +
    `top:calc(${row(closer)} * ${start - FIRST});height:${
      closer ? "30px" : "calc(0.3vw + 5.9px)"
    }`;
}

/**
 * The frame around the week in view. It is white like snow over a hidden week,
 * and takes the color of the reading when the week opens.
 */
export function frameStyle(
  closer: boolean,
  start: number,
  week: number,
  temperature: number,
  struck: boolean,
  open: boolean,
): string {
  return "position:absolute;z-index:3;border:0;padding:0;min-width:0;" +
    "min-height:0;border-radius:2px;font-size:inherit;cursor:pointer;" +
    "box-shadow:0 0 0 2px #14233a,0 0 0 4px #ffffff;" +
    "transition:left 120ms ease,top 120ms ease,background-color " +
    `${open ? 500 : 0}ms ease;` + text(temperature) +
    `background-color:${
      !open ? "#ffffff" : struck ? STRUCK : colorOf(temperature)
    };` +
    `left:${week * 4}ch;top:calc(${row(closer)} * ${start - FIRST});` +
    size(closer);
}

/** A memory on the chart, in the color of how the week felt. */
export function dotStyle(
  start: number,
  week: number,
  warmth: number,
  earlier: number,
  closer: boolean,
): string {
  const at = `${memoryColor(warmth)};left:calc(${week * 4}ch + ${
    earlier * (closer ? 13 : 4) + 2
  }px);top:calc(${row(closer)} * ${start - FIRST}`;
  // Each of these is one text, since joining many costs too much for a list.
  return closer
    ? `position:absolute;z-index:4;border-radius:50%;box-shadow:0 0 0 1px #14233a,0 0 0 2px #ffffff;width:12px;height:12px;background-color:${at} + 8px)`
    : `position:absolute;z-index:4;border-radius:50%;box-shadow:0 0 0 1px #14233a,0 0 0 2px #ffffff;width:6px;height:6px;background-color:${at} + 0.15vw - 0.6px)`;
}

/** The snow at Christmas, as a bar beside its winter. */
export function barStyle(start: number, depth: number): string {
  return "position:absolute;top:1px;bottom:1px;border-radius:0 3px 3px 0;" +
    "left:calc(208ch + 0.4vw + 2px);" +
    `background-color:#5e87b0;width:calc(0.09vw * ${depth});` +
    `transition:width 900ms ease ${(start - FIRST) * 22}ms`;
}

/** A bar's depth in centimeters. */
export const BAR_NAME =
  "position:absolute;left:calc(100% + 3px);top:-2px;white-space:nowrap;font-size:10px;line-height:11px;font-family:system-ui,sans-serif;color:#34485f";

/** The name of a winter at the left edge of the chart. */
export const WINTER_NAME =
  "position:absolute;right:calc(100% + 7px);top:-1px;white-space:nowrap;font-size:11px;line-height:12px;font-family:system-ui,sans-serif;font-variant-numeric:tabular-nums;color:#4a5d73";

/** The name of a month over the chart, at its first day. */
export function monthStyle(days: number): string {
  return `position:absolute;bottom:calc(100% + 5px);left:${
    Math.round(days / 0.364) / 10
  }%;font-size:11px;line-height:12px;font-family:system-ui,sans-serif;` +
    "color:#4a5d73";
}

/** A name that follows the week in view along an edge of the chart. */
const TAG =
  "position:absolute;white-space:nowrap;font-size:11px;line-height:12px;font-family:system-ui,sans-serif;font-variant-numeric:tabular-nums;padding:2px 4px;border-radius:4px;background-color:#14233a;color:#ffffff;z-index:4;";

/** The name of the winter in view. */
export function winterTagStyle(closer: boolean, start: number): string {
  return `${TAG}right:calc(100% + 2px);` +
    (closer
      ? "top:calc(50% - 8px)"
      : `transition:top 120ms ease;top:calc((0.3vw + 5.9px) * ${
        start - FIRST
      } + 0.15vw - 5px)`);
}

/** The name of the week in view. */
export function weekTagStyle(closer: boolean, week: number): string {
  return `${TAG}bottom:calc(100% + 20px);` +
    (closer
      ? "left:calc(50% - 22px)"
      : `transition:left 120ms ease;left:calc(${
        Math.round((week * 4 + 2) / 0.208) / 10
      }% - 22px)`);
}

/** The name of a nearby winter beside the close view. */
export function nearWinterStyle(offset: number): string {
  return "position:absolute;right:calc(100% + 7px);white-space:nowrap;" +
    "font-size:11px;line-height:12px;font-family:system-ui,sans-serif;color:#4a5d73;" +
    `font-variant-numeric:tabular-nums;top:calc(50% + ${offset * 30 - 6}px)`;
}
