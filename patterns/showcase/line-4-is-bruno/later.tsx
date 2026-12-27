/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * What was added to a line since it was given, on the map of who gave it.
 *
 * The line lives in another space, and the map reads its `later`. A view can
 * repeat an element for its own stored rows or for a list of literals, but not
 * for the rows of another space. The additions therefore fill a fixed number of
 * slots, and their text has rows of one length, which is the cheapest to take
 * apart: the compiler makes a copy of this work for each slot.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { down } from "./geometry.ts";

/**
 * A new stop: its dot on the track, and its name on a plate below others. All
 * of it stands above a line without height, so that it covers no other stop.
 */
const STOP =
  "position:absolute;z-index:4;top:156px;width:160px;height:0;display:flex;align-items:flex-end;justify-content:center;border:0 solid;border-color:inherit";
const DOT =
  "position:absolute;left:76px;top:-80px;width:8px;height:8px;border-radius:4px;background-color:#ffffff";
const LEADER =
  "position:absolute;left:79px;top:-70px;width:1px;height:46px;background-color:#8d99aa";
const NAME =
  "flex-shrink:0;padding:2px 6px;border:2px solid;border-color:inherit;border-radius:4px;background-color:#ffffff;white-space:nowrap;font-weight:600";
/** What someone wrote stands under the plate of the time without service. */
const WORDS =
  "position:absolute;z-index:3;top:99px;width:200px;max-height:48px;overflow:hidden;font-size:13px;line-height:16px;font-weight:500;font-style:italic;text-align:center";

interface LaterProps {
  /** New stops, as `laterStops()` writes them. The first eight are drawn. */
  stops: string;
  /** What was written about time without service, as from `laterWords()`. */
  words: string;
  /** The number of the line and the level it runs on. */
  line: number;
  level: number;
}

export const LaterStops = pattern((p: PatternState<LaterProps>) => ({
  [UI]: (
    <div
      style={`--t${p.line}:inherit;--l${p.line}:inherit;color:var(--t${p.line});border:0 solid var(--l${p.line});position:absolute;left:0;right:0;top:${
        down(p.level) - 80
      }px;height:0`}
    >
      {[0, 1, 2, 3, 4, 5, 6, 7].map((slot) => (
        <div
          style={`${STOP};left:calc(${
            p.stops.slice(slot * 100, slot * 100 + 8)
          } - 80px)`}
        >
          <span style={LEADER} />
          <span style={DOT} />
          <span style={NAME}>
            {p.stops.slice(slot * 100 + 8, slot * 100 + 100)}
          </span>
        </div>
      ))}
      {[0, 1].map((slot) => (
        <div
          style={`${WORDS};left:calc(${
            p.words.slice(slot * 200, slot * 200 + 8)
          } - 100px)`}
        >
          {p.words.slice(slot * 200 + 8, slot * 200 + 200)}
        </div>
      ))}
    </div>
  ),
}));
