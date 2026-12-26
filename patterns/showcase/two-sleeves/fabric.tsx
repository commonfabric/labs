/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Drawings of the knitted fabric.
 *
 * Drawing data in an SVG is fixed when a pattern is compiled, while its
 * `currentColor` follows the element around it. Each round is therefore seven
 * fixed drawings on top of each other. Drawing `k` holds every stitch that lies
 * `k` stitches from the middle of a star. Seven colors then paint a round with
 * any number of stitches. Every path repeats the outline of one stitch, which is
 * ten units wide. The colors arrive as one string of seven letters per color,
 * because a drawing that only cuts a string is cheap to compile and to run.
 *
 * The patterns here take plain values and hold no controls. The page places its
 * buttons around them.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  answerHalf,
  answerRow,
  answerStitches,
  answerView,
  fabric,
  GUTTER,
  nearShade,
  nearStitches,
  needle,
  sleevePlace,
  sleeveSlip,
  slipBlock,
  slipStitch,
  veil,
} from "./layout.ts";
import type { Side } from "./schemas.ts";

/** One round of the chart on both sleeves. */
interface ChartRowInput {
  /** The colors of the round, from `paint`. */
  paint: string;
  /** How wide the drawing is on the left sleeve, from `drawingSize`. */
  left: string;
  /** How wide the drawing is on the right sleeve. */
  right: string;
}

/**
 * Draws a round across both sleeves in full color. `SleeveShape` covers what
 * lies beside or ahead of the fabric.
 */
export const ChartRow = pattern((s: PatternState<ChartRowInput>) => ({
  [UI]: (
    <div style={`display:flex;gap:${GUTTER}`}>
      {["left", "right"].map((side) => (
        <div style={fabric(s.paint)}>
          <div style={side === "left" ? s.left : s.right}>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(0, 7)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M110.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM230.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM350.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(7, 14)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM100.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM120.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM220.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM240.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM340.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM360.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM460.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(14, 21)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M10.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM90.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM130.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM210.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM250.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM330.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM370.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM450.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(21, 28)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M20.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM80.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM140.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM200.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM260.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM320.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM380.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM440.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(28, 35)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M30.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM70.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM150.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM190.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM270.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM310.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM390.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM430.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(35, 42)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M40.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM60.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM160.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM180.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM280.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM300.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM400.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM420.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(42, 49)}`}
            >
              <svg viewBox="0 0 470 16" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M50.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM170.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM290.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0zM410.1 0v4.5q0 4 1.9 7.8V16h2.9V9q0-3-.9-4.5V0zm9.8 0v4.5q0 4-1.9 7.8V16h-2.9V9q0-3 .9-4.5V0z"
                />
              </svg>
            </span>
          </div>
        </div>
      ))}
    </div>
  ),
}));

/** How far a sleeve has come. */
interface SleeveShapeInput {
  side: Side;
  /** Rounds finished on this sleeve. */
  done: number;
}

/**
 * Narrows a sleeve toward the cuff, fades the rounds ahead and lays the needle
 * across. Both sleeves have the same outline, because each knitter's counts
 * give the same width: 27.5 cm at the cuff and 37 cm at the top.
 */
export const SleeveShape = pattern((s: PatternState<SleeveShapeInput>) => ({
  [UI]: (
    <div style={sleevePlace(s.side)}>
      <div style="position: absolute; top: 0; left: -1px; right: -1px; line-height: 0; color: #dde5e9">
        <svg viewBox="0 0 470 936" width="100%">
          <path
            fill="currentColor"
            d="M-2 78L60 858V938H-2zM472 78L410 858V938H472z"
          />
        </svg>
      </div>
      <div style={veil(s.done)} />
      <div style={needle(s.done)} />
      <div style="position: absolute; top: 100%; left: 12.8%; width: 74.4%; aspect-ratio: 240 / 52; line-height: 0; color: #27476b; background-color: #16293f; border-radius: 0 0 7px 7px; overflow: hidden">
        <svg viewBox="0 0 240 52" width="100%" height="100%">
          <path
            fill="currentColor"
            d="M2 -4h9v60h-9zM18 -4h9v60h-9zM34 -4h9v60h-9zM50 -4h9v60h-9zM66 -4h9v60h-9zM82 -4h9v60h-9zM98 -4h9v60h-9zM114 -4h9v60h-9zM130 -4h9v60h-9zM146 -4h9v60h-9zM162 -4h9v60h-9zM178 -4h9v60h-9zM194 -4h9v60h-9zM210 -4h9v60h-9zM226 -4h9v60h-9z"
          />
        </svg>
      </div>
    </div>
  ),
}));

/** A change and the sleeves it may lie on. */
interface SleeveSlipInput {
  round: number;
  side: Side;
  from: number;
  to: number;
  yarns: string;
  /** Whether both sleeves have the change. */
  shared: boolean;
  leftGauge: number;
  leftDone: number;
  rightGauge: number;
  rightDone: number;
}

/** Marks the changed stitches where they lie on the sleeves. */
export const SleeveSlip = pattern((s: PatternState<SleeveSlipInput>) => ({
  [UI]: (
    <div>
      {["left", "right"].map((side) => (
        <div style={sleevePlace(side === "left" ? "left" : "right")}>
          <div
            style={sleeveSlip(
              s.round,
              s.from,
              s.to,
              side === "left" ? s.leftGauge : s.rightGauge,
              side === "left" ? s.leftDone : s.rightDone,
              s.shared || s.side === side,
            )}
          >
            {[0, 1, 2, 3, 4, 5].map((i) => (
              <span style={slipBlock(s.yarns, i)} />
            ))}
          </div>
        </div>
      ))}
    </div>
  ),
}));

/** One round close up, twenty-five stitches wide. */
interface NearRoundInput {
  /** The colors of the round, from `paint`. */
  paint: string;
  /** Drawn as fabric when it is knit, and as chart squares before. */
  knitted: boolean;
  /** Where the round lies in the close-up, from `nearPlace`. */
  place: string;
}

/** Draws one round of the working chart. */
export const NearRound = pattern((s: PatternState<NearRoundInput>) => ({
  [UI]: (
    <div style={`${s.place};background-color:${nearShade(s.paint, s.knitted)}`}>
      {s.knitted
        ? (
          <div style="position: relative; aspect-ratio: 250 / 11.8">
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(0, 7)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM120.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM240.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(7, 14)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M10.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM110.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM130.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM230.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(14, 21)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M20.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM100.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM140.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM220.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(21, 28)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M30.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM90.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM150.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM210.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(28, 35)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M40.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM80.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM160.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM200.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(35, 42)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M50.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM70.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM170.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM190.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(42, 49)}`}
            >
              <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M60.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM180.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                />
              </svg>
            </span>
          </div>
        )
        : (
          <div style="position: relative; aspect-ratio: 250 / 9.2">
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(0, 7)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M.4 .4h9.2v8.4h-9.2zM120.4 .4h9.2v8.4h-9.2zM240.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(7, 14)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M10.4 .4h9.2v8.4h-9.2zM110.4 .4h9.2v8.4h-9.2zM130.4 .4h9.2v8.4h-9.2zM230.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(14, 21)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M20.4 .4h9.2v8.4h-9.2zM100.4 .4h9.2v8.4h-9.2zM140.4 .4h9.2v8.4h-9.2zM220.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(21, 28)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M30.4 .4h9.2v8.4h-9.2zM90.4 .4h9.2v8.4h-9.2zM150.4 .4h9.2v8.4h-9.2zM210.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(28, 35)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M40.4 .4h9.2v8.4h-9.2zM80.4 .4h9.2v8.4h-9.2zM160.4 .4h9.2v8.4h-9.2zM200.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(35, 42)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M50.4 .4h9.2v8.4h-9.2zM70.4 .4h9.2v8.4h-9.2zM170.4 .4h9.2v8.4h-9.2zM190.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
            <span
              style={`position:absolute;inset:0;color:${s.paint.slice(42, 49)}`}
            >
              <svg viewBox="0 0 250 9.2" width="100%" height="100%">
                <path
                  fill="currentColor"
                  d="M60.4 .4h9.2v8.4h-9.2zM180.4 .4h9.2v8.4h-9.2z"
                />
              </svg>
            </span>
          </div>
        )}
    </div>
  ),
}));

/** A change close up. */
interface NearSlipInput {
  /** The round's place in the close-up, from `nearPlace`. */
  place: string;
  /** Offsets of the first and the last changed stitch, and of the middle. */
  from: number;
  to: number;
  center: number;
  /** The yarns that were knit, and the ones the chart asks for. */
  yarns: string;
  charted: string;
}

/** Draws changed stitches over a round of the working chart. */
export const NearSlip = pattern((s: PatternState<NearSlipInput>) => ({
  [UI]: (
    <div style={s.place}>
      <div style={nearStitches(s.from, s.to, s.center)}>
        {[0, 1, 2, 3, 4, 5].map((i) => (
          <span style={slipStitch(s.yarns, s.charted, i)}>
            <svg viewBox="0 0 10 11.8" width="100%">
              <path
                fill="currentColor"
                d="M.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
              />
            </svg>
          </span>
        ))}
      </div>
    </div>
  ),
}));

/** A change and the five rounds around it. */
interface TwoWaysInput {
  /** The colors of the five rounds from the bottom, from `paintRows`. */
  paint: string;
  /** Offsets of the first and the last changed stitch. */
  from: number;
  to: number;
  /** The yarns that were knit, and the ones the chart asks for. */
  yarns: string;
  charted: string;
}

/** Shows the rounds with the change on the left and by the chart on the right. */
export const TwoWays = pattern((s: PatternState<TwoWaysInput>) => ({
  [UI]: (
    <div style="position: relative; aspect-ratio: 512 / 88">
      {["same", "chart"].map((answer) => (
        <div style={answerHalf(answer === "same" ? "same" : "chart")}>
          <div style={answerView(s.from, s.to)}>
            {[0, 1, 2, 3, 4].map((i) => (
              <div style={answerRow(s.paint, i)}>
                <div style="position: relative; aspect-ratio: 250 / 11.8">
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56, i * 56 + 7)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM120.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM240.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56 + 7, i * 56 + 14)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M10.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM110.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM130.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM230.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56 + 14, i * 56 + 21)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M20.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM100.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM140.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM220.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56 + 21, i * 56 + 28)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M30.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM90.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM150.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM210.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56 + 28, i * 56 + 35)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M40.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM80.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM160.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM200.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56 + 35, i * 56 + 42)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M50.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM70.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM170.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM190.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                  <span
                    style={`position:absolute;inset:0;color:${
                      s.paint.slice(i * 56 + 42, i * 56 + 49)
                    }`}
                  >
                    <svg viewBox="0 0 250 11.8" width="100%" height="100%">
                      <path
                        fill="currentColor"
                        d="M60.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2zM180.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                </div>
              </div>
            ))}
            <div style="position: absolute; left: 0; right: 0; top: 40%; height: 20%">
              <div style={answerStitches(s.from, s.to)}>
                {[0, 1, 2, 3, 4, 5].map((i) => (
                  <span
                    style={slipStitch(
                      answer === "same" ? s.yarns : s.charted,
                      s.charted + s.yarns,
                      i,
                    )}
                  >
                    <svg viewBox="0 0 10 11.8" width="100%">
                      <path
                        fill="currentColor"
                        d="M.5 .6q4.6 .9 4.5 11.2q-5-1.2-4.5-11.2zm9 0q-4.6 .9-4.5 11.2q5-1.2 4.5-11.2z"
                      />
                    </svg>
                  </span>
                ))}
              </div>
            </div>
          </div>
        </div>
      ))}
    </div>
  ),
}));
