/** @jsxImportSource @commonfabric/pattern-language */

/** One small box for each bar of the piece. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Bar } from "./schemas.ts";

/** Darker with every singer who has trouble there. */
function shadeOf(singers: number, owns: boolean): string {
  return singers === 0
    ? "#fffdf7;color:#5f5747"
    : !owns
    ? "#3b5382;color:#ffffff"
    : singers === 1
    ? "#d5dcec;color:#2b2723"
    : singers === 2
    ? "#a5b3d3;color:#2b2723"
    : singers === 3
    ? "#6d81b0;color:#ffffff"
    : singers < 6
    ? "#3b5382;color:#ffffff"
    : "#1d2c4d;color:#ffffff";
}

/** Twenty-eight in a row on a wide page, fourteen on a narrow one. */
function box(
  singers: number,
  owns: boolean,
  planned: boolean,
  shown: boolean,
  chosen: boolean,
): string {
  return `box-sizing:border-box;flex:0 0 auto;height:36px;width:calc((100% - 42px) / 14);max-width:calc((100% - 42px) / 14 - (100% - 640px) * 999);min-width:calc((100% - 84px) / 28);padding:0;font-family:inherit;font-size:12px;cursor:pointer;border-radius:3px;border:${
    shown
      ? "3px solid #b3261e"
      : chosen
      ? "3px solid #2b2723"
      : "1px solid #bdb199"
  };border-bottom:${
    planned
      ? "5px solid #b3261e"
      : shown
      ? "3px solid #b3261e"
      : "1px solid #bdb199"
  };background:${shadeOf(singers, owns)}`;
}

function boxLabel(
  verb: string,
  bar: number,
  singers: number,
  owns: boolean,
  planned: boolean,
): string {
  return `${verb} ${bar}${
    singers === 0
      ? ""
      : !owns
      ? ", marked by you"
      : singers === 1
      ? ", 1 singer has trouble"
      : `, ${singers} singers have trouble`
  }${planned ? ", in the plan" : ""}`;
}

export interface Boxes {
  bars: Bar[];

  /** One digit for each bar: how many singers have trouble there. */
  heat: string;

  /** One digit for each bar: 1 if the bar is in the plan. */
  planned: string;
  owns: boolean;
  mode: number;
  now: number;
  chosen: number;
  start: number;
  go: Verb<{ bar: number }>;
  pick: Verb<{ bar: number; first: number }>;
  tap: Verb<{ bar: number }>;
}

/** What a row of digits says about one bar. */
export function digit(text: string, bar: number): number {
  return Number(text.slice(bar - 1, bar));
}

export const Strip = pattern((s: PatternState<Boxes>) => ({
  [UI]: (
    <div style="display:flex;flex-wrap:wrap;gap:3px">
      {s.mode === 0 && s.bars.map((b) => (
        <button
          type="button"
          aria-label={boxLabel(
            "Bar",
            b.number,
            digit(s.heat, b.number),
            s.owns,
            digit(s.planned, b.number) > 0,
          )}
          data-pending-group="bar"
          data-pending-text={`Bar ${b.number}`}
          onClick={() => s.go({ bar: b.number })}
          style={box(
            digit(s.heat, b.number),
            s.owns,
            digit(s.planned, b.number) > 0,
            s.now === b.number,
            s.chosen === b.number,
          )}
        >
          {b.number}
        </button>
      ))}
      {s.mode === 0 && (
        <span data-pending-output="bar" style="flex-basis:100%">
          {s.chosen === 0 ? "Choose a bar" : `Bar ${s.chosen}`}
        </span>
      )}
      {s.mode === 1 && s.bars.map((b) => (
        <button
          type="button"
          aria-label={boxLabel(
            "Rehearse bar",
            b.number,
            digit(s.heat, b.number),
            s.owns,
            digit(s.planned, b.number) > 0,
          )}
          onClick={() => s.pick({ bar: b.number, first: s.start })}
          style={box(
            digit(s.heat, b.number),
            s.owns,
            digit(s.planned, b.number) > 0,
            s.now === b.number,
            s.start === b.number,
          )}
        >
          {b.number}
        </button>
      ))}
      {s.mode === 2 && s.bars.map((b) => (
        <button
          type="button"
          aria-label={boxLabel(
            "Show everybody bar",
            b.number,
            digit(s.heat, b.number),
            s.owns,
            digit(s.planned, b.number) > 0,
          )}
          onClick={() => s.tap({ bar: b.number })}
          style={box(
            digit(s.heat, b.number),
            s.owns,
            digit(s.planned, b.number) > 0,
            s.now === b.number,
            s.now === b.number,
          )}
        >
          {b.number}
        </button>
      ))}
    </div>
  ),
}));

/** The same boxes under the score, for singers. */
export const StripBelow = pattern((s: PatternState<Boxes>) => ({
  [UI]: (
    <Strip
      bars={s.bars}
      heat={s.heat}
      planned={s.planned}
      owns={s.owns}
      mode={s.mode}
      now={s.now}
      chosen={s.chosen}
      start={s.start}
      go={s.go}
      pick={s.pick}
      tap={s.tap}
    />
  ),
}));
