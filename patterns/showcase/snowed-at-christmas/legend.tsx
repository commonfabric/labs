/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Explains the colors and marks of the chart. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { colorOf } from "./chart.ts";

/** One color of the scale. */
function swatch(color: string): string {
  return `display:inline-block;width:18px;height:12px;background-color:${color}`;
}

/** The temperatures at both ends of the scale. */
interface LegendInput {
  coldest: string;
  warmest: string;
  /** Whether bars for the snow at Christmas stand beside the chart. */
  bars: boolean;
}

/** The scale of temperatures, a hidden week and a memory. */
export const Legend = pattern((s: PatternState<LegendInput>) => ({
  [UI]: (
    <div style="display:flex;flex-wrap:wrap;gap:6px 18px;align-items:center">
      <span>
        {s.coldest}{" "}
        {[-11, -8, -5, -2, 0.5, 3, 6, 9, 12, 14.5, 17, 20].map((degree) => (
          <span style={swatch(colorOf(degree))} />
        ))} {s.warmest}
      </span>
      <span>
        <span style="display:inline-block;width:18px;height:12px;background-color:#ffffff;border-radius:2px" />
        {" "}
        hidden
      </span>
      <span>
        <span style="display:inline-block;width:8px;height:8px;border-radius:50%;background-color:#83b3d8;box-shadow:0 0 0 1px #14233a" />
        {" "}
        remembered
      </span>
      {s.bars && (
        <span>
          <span style="display:inline-block;width:18px;height:8px;background-color:#5e87b0;border-radius:0 3px 3px 0" />
          {" "}
          snow at Christmas in cm
        </span>
      )}
    </div>
  ),
}));
