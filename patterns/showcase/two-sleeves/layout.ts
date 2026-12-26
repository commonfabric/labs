/** Where rounds, changes and controls sit on the page. */

import { ROUNDS } from "./chart.ts";
import { halfFront, REPEAT } from "./knitting.ts";
import type { Side } from "./schemas.ts";
import { ink, onYarn, shadeOf } from "./yarn.ts";

/** Stitches in the widest drawing of a sleeve. */
const SLEEVE_COLUMNS = 47;

/** Stitches across a round in the close-up. */
const NEAR_COLUMNS = 25;

/** The gap between the sleeves, which holds the round numbers. */
export const GUTTER = "calc(20px + 2.4vw)";

/** The pixels a stitch takes in the strip of the round to knit. */
const CELL = 24;

/** The pixels a round takes in the close-up. The strip is two rounds high. */
const ROW = 22;

/** A share of a whole, as a percentage. */
function percent(share: number): string {
  return `${Math.round(share * 100000) / 1000}%`;
}

// ---------------------------------------------------------------------------
// The two sleeves
// ---------------------------------------------------------------------------

/** Stitches across the front of a sleeve at its widest round. */
function widest(gauge: number): number {
  return 2 * halfFront(gauge, ROUNDS) + 1;
}

/** The piece of a sleeve that one round fills, in the shade between stitches. */
export function fabric(paint: string): string {
  return `flex:1 1 0;min-width:0;aspect-ratio:47 / 0.86667;overflow:hidden;line-height:0;` +
    `background-color:${paint.slice(49, 56)}`;
}

/**
 * Fits the drawing of forty-seven stitches to the stitches of a sleeve. The
 * drawing starts a little above its round and ends below it, which hides how a
 * browser rounds a height of two or three pixels.
 */
export function drawingSize(gauge: number): string {
  const columns = widest(gauge);
  return `position:relative;aspect-ratio:470 / 16;` +
    `margin-top:${percent(-0.36 / columns)};` +
    `width:${percent(SLEEVE_COLUMNS / columns)};` +
    `margin-left:${percent((columns - SLEEVE_COLUMNS) / columns / 2)}`;
}

/** Lays an empty sheet over one of the sleeves. */
export function sleevePlace(side: Side): string {
  return `position:absolute;top:0;bottom:0;${side}:0;` +
    `width:calc(50% - 10px - 1.2vw)`;
}

/** Fades the rounds that are not knit yet. */
export function veil(done: number): string {
  return `position:absolute;top:0;left:0;right:0;opacity:0.74;` +
    `background-color:#dde5e9;transition:bottom 900ms ease;` +
    `bottom:${percent(done / ROUNDS)}`;
}

/** Lays the needle between the finished and the waiting rounds. */
export function needle(done: number): string {
  return `position:absolute;left:-2%;right:-2%;height:7px;border-radius:4px;` +
    `background-color:#c99257;box-shadow:0 1px 3px #16283d66;` +
    `transition:bottom 900ms ease;` +
    `display:${done < ROUNDS ? "block" : "none"};` +
    `bottom:calc(${percent(done / ROUNDS)} - 3px)`;
}

/** Places changed stitches on a sleeve, if they lie on the half in view. */
export function sleeveSlip(
  round: number,
  from: number,
  to: number,
  gauge: number,
  done: number,
  applies: boolean,
): string {
  const columns = widest(gauge);
  const middle = (columns - 1) / 2;
  const shown = applies && Math.max(from, -to) <= middle;
  return `position:absolute;display:${shown ? "flex" : "none"};` +
    `flex-direction:row-reverse;overflow:hidden;` +
    `bottom:${percent((round - 1) / ROUNDS)};height:${percent(1 / ROUNDS)};` +
    `left:${percent((middle + to) / columns)};` +
    `width:${percent((from - to + 1) / columns)};` +
    `opacity:${round <= done ? "1" : "0.45"};box-shadow:0 0 0 2px #f3b43f`;
}

/** Fills one changed stitch on a sleeve, where it is too small for a drawing. */
export function slipBlock(yarns: string, i: number): string {
  return `flex:1 1 0;display:${i < yarns.length ? "block" : "none"};` +
    `background-color:${ink(yarns.slice(i, i + 1))}`;
}

/**
 * Colors one changed stitch, or hides a place beyond the end of the run.
 * `charted` holds the other yarn of the round, which shows between stitches.
 */
export function slipStitch(yarns: string, charted: string, i: number): string {
  return `position:relative;flex:1 1 0;overflow:hidden;` +
    `display:${i < yarns.length ? "block" : "none"};` +
    `color:${ink(yarns.slice(i, i + 1))};` +
    `background-color:${shadeOf(yarns + charted)}`;
}

/** Places a round number between the sleeves. */
export function axisLabel(round: number): string {
  return `position:absolute;left:0;right:0;text-align:center;font-size:12px;` +
    `line-height:14px;color:#53677a;font-variant-numeric:tabular-nums;` +
    `bottom:calc(${percent((round - 0.5) / ROUNDS)} - 7px)`;
}

/** Places a flag beside the round it points at, outside the sleeves. */
export function flag(
  side: Side,
  round: number,
  kind: "note" | "open" | "settled",
): string {
  return `position:absolute;${side === "left" ? "right" : "left"}:100%;` +
    `bottom:calc(${percent((round - 0.5) / ROUNDS)} - 7px - 0.25vw);` +
    `height:calc(14px + 0.5vw);line-height:calc(10px + 0.5vw);` +
    `min-width:calc(18px + 0.5vw);padding:0 calc(1px + 0.3vw);` +
    `margin:0 calc(3px + 0.2vw);box-sizing:border-box;border-radius:11px;` +
    `font-family:inherit;font-size:calc(9px + 0.24vw);font-weight:700;` +
    `white-space:nowrap;cursor:pointer;` +
    `font-variant-numeric:tabular-nums;` +
    (kind === "note"
      ? `border:2px solid transparent;background-color:transparent;color:#53677a`
      : kind === "settled"
      ? `border:2px solid #b5482b;background-color:transparent;color:#a03d22`
      : `border:2px solid #b5482b;background-color:#b5482b;color:#ffffff`);
}

// ---------------------------------------------------------------------------
// Rounds close up
// ---------------------------------------------------------------------------

/** Places something `step` rounds above the middle of the close-up. */
export function nearPlace(step: number): string {
  const lift = step > 0 ? ROW : 0;
  return `position:absolute;left:0;right:0;overflow:hidden;line-height:0;` +
    `bottom:${(step + 4) * ROW + lift}px;height:${ROW}px`;
}

/** The color between the stitches or squares of a round in the close-up. */
export function nearShade(paint: string, knitted: boolean): string {
  return knitted ? paint.slice(49, 56) : "#aab6bf";
}

/** One of the two halves in which a decision shows both answers. */
export function answerHalf(answer: "same" | "chart"): string {
  return `position:absolute;top:0;bottom:0;width:calc(50% - 6px);` +
    `${answer === "same" ? "left" : "right"}:0;overflow:hidden;` +
    `border-radius:8px`;
}

/** The middle of the star nearest to a change. */
function nearestStar(from: number, to: number): number {
  return Math.round((from + to) / 2 / REPEAT) * REPEAT;
}

/**
 * Magnifies the twenty-five stitches of an answer until thirteen fill its half,
 * with the change in the middle.
 */
export function answerView(from: number, to: number): string {
  const aside = (from + to) / 2 - nearestStar(from, to);
  return `position:absolute;top:0;bottom:0;` +
    `width:${percent(NEAR_COLUMNS / 13)};left:${percent(-(6 + aside) / 13)}`;
}

/** Frames the changed stitches in an answer. */
export function answerStitches(from: number, to: number): string {
  return `${nearStitches(from, to, nearestStar(from, to))};` +
    `box-shadow:0 0 0 3px #f3b43f`;
}

/** Places one of the five rounds that an answer shows. */
export function answerRow(paint: string, i: number): string {
  const between = paint.slice(i * 56 + 49, i * 56 + 56);
  return between.trim() === ""
    ? "display:none"
    : `position:absolute;left:0;right:0;overflow:hidden;line-height:0;` +
      `bottom:${percent(i / 5)};height:${percent(1.01 / 5)};` +
      `background-color:${between}`;
}

/** Places changed stitches among the twenty-five around `center`. */
export function nearStitches(from: number, to: number, center: number): string {
  return `position:absolute;top:0;bottom:0;display:flex;line-height:0;` +
    `flex-direction:row-reverse;` +
    `left:${percent((12 + to - center) / NEAR_COLUMNS)};` +
    `width:${percent((from - to + 1) / NEAR_COLUMNS)}`;
}

// ---------------------------------------------------------------------------
// The strip of the round to knit
// ---------------------------------------------------------------------------

/** Colors a square, or leaves a gap where the round has already ended. */
export function square(yarn: string, exists: boolean): string {
  return `flex:none;width:${CELL}px;height:46px;padding:0;margin:0;` +
    `box-sizing:border-box;border:1px solid #16283d33;border-radius:0;` +
    `font-family:inherit;font-size:15px;font-weight:700;line-height:44px;` +
    `text-align:center;opacity:${exists ? "1" : "0"};` +
    `background-color:${ink(yarn)};color:${onYarn(yarn)}`;
}

/** Outlines the picked squares, counted from the right edge of the strip. */
export function pickFrame(right: number, count: number): string {
  return `position:absolute;top:0;bottom:0;right:${right * CELL}px;` +
    `width:${count * CELL}px;box-shadow:0 0 0 4px #f3b43f;` +
    `display:${count > 0 ? "block" : "none"}`;
}

/** Frames the stitches to repeat, starting five stitches before the middle. */
export function repeatFrame(span: number): string {
  return `position:absolute;top:0;bottom:0;right:${7 * CELL}px;` +
    `width:${span * CELL}px;box-sizing:border-box;` +
    `border-left:3px solid #f3b43f;border-right:3px solid #f3b43f;` +
    `display:${span <= 2 ? "none" : "block"}`;
}

/** Places a round's number beside its row in the close-up. */
export function rowLabel(step: number, exists: boolean): string {
  const lift = step > 0 ? ROW : step === 0 ? ROW / 2 : 0;
  return `position:absolute;right:0;width:27px;text-align:right;` +
    `font-size:13px;line-height:${ROW}px;font-variant-numeric:tabular-nums;` +
    `bottom:${(step + 4) * ROW + lift}px;` +
    `color:${step === 0 ? "#16283d" : "#5b6e7f"};` +
    `font-weight:${step === 0 ? "700" : "500"};opacity:${exists ? "1" : "0"}`;
}
