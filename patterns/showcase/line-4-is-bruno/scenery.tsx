/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** What a map shows besides its lines. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  columnDays,
  columnsStyle,
  monthName,
  MONTHS_STYLE,
  monthStyle,
} from "./layout.ts";
import type { Zoom } from "./state.ts";

/** The months of two years. */
// deno-lint-ignore ban-types -- This drawing has no configurable fields.
export const Months = pattern((_s: PatternState<{}>) => ({
  [UI]: (
    <div style={MONTHS_STYLE}>
      {[
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        15,
        16,
        17,
        18,
        19,
        20,
        21,
        22,
        23,
      ].map((month) => (
        <div style={monthStyle(month)}>
          <div style="font-size:13px;line-height:26px;font-weight:700;letter-spacing:0.12em;text-align:center;color:#55637a">
            {monthName(month)}
          </div>
        </div>
      ))}
    </div>
  ),
}));

/** The coast, which follows the angles of the tracks. */
// deno-lint-ignore ban-types -- This drawing has no configurable fields.
export const Sea = pattern((_s: PatternState<{}>) => ({
  [UI]: (
    <div style="position:absolute;left:61%;right:0;top:572px;bottom:-600px;color:#d9ebf5">
      <svg viewBox="0 0 104 104" width="104" height="104">
        <path
          d="M0 104V94Q0 88 4.24 83.76L83.76 4.24Q88 0 94 0H104V104Z"
          fill="currentColor"
        />
      </svg>
      <div style="position:absolute;left:103px;right:0;top:0;bottom:0;background-color:currentColor" />
      <div style="position:absolute;left:0;right:0;top:103px;bottom:0;background-color:currentColor" />
      <div style="position:absolute;right:12px;top:26px;font-size:21px;line-height:24px;font-weight:500;letter-spacing:0.42em;color:#4f7f9e">
        MEDITERRANEAN
      </div>
    </div>
  ),
}));

/** What the marks on the map stand for. */
// deno-lint-ignore ban-types -- This drawing has no configurable fields.
export const MapKey = pattern((_s: PatternState<{}>) => ({
  [UI]: (
    <div style="position:absolute;right:30px;bottom:16px;font-size:14px;line-height:18px;font-weight:600;color:#33475f">
      <div style="display:flex;align-items:center;justify-content:flex-end;gap:20px">
        <span style="display:flex;align-items:center;gap:7px">
          <span style="display:block;width:12px;height:12px;border-radius:6px;background-color:#ffffff;box-sizing:border-box;border:2px solid #55637a" />
          Stop
        </span>
        <span style="display:flex;align-items:center;gap:7px">
          <span style="display:block;width:13px;height:24px;border-radius:7px;background-color:#ffffff;box-sizing:border-box;border:3px solid #14213d" />
          Two lines meet
        </span>
        <span style="display:flex;align-items:center;gap:7px">
          <span style="display:block;width:30px;height:10px;background-color:#ffffff;box-sizing:border-box;border:2px solid #55637a" />
          No service
        </span>
        <span style="display:flex;align-items:center;gap:7px">
          <span style="display:block;width:6px;height:20px;background-color:#55637a" />
          Terminus
        </span>
      </div>
    </div>
  ),
}));

interface DropProps {
  /** The day of the stop that is being moved. */
  date: string;
  zoom: Zoom;
  month: number;
  year: number;
}

/** The day that a stop gets in each column when it is dropped there. */
export const DropDays = pattern((p: PatternState<DropProps>) => {
  const days = columnDays(p.date, p.zoom, p.month, p.year);
  return {
    [UI]: (
      <div style={`${columnsStyle(p.zoom, p.month, p.year)};z-index:7`}>
        {[
          0,
          1,
          2,
          3,
          4,
          5,
          6,
          7,
          8,
          9,
          10,
          11,
          12,
          13,
          14,
          15,
          16,
          17,
          18,
          19,
          20,
          21,
          22,
          23,
          24,
          25,
          26,
          27,
          28,
          29,
          30,
        ].map((column) => (
          <span style="display:block;padding:20px 0 0;font-size:12px;line-height:18px;font-weight:700;text-align:center;color:#14213d">
            {days.slice(column * 2, column * 2 + 2)}
          </span>
        ))}
      </div>
    ),
  };
});
