/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Draws the use per day of twelve months, and the year before as a line. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { monthName } from "./dates.ts";
import type { Kind } from "./meter.ts";
import { MUTED, SMALL, tint } from "./styles.ts";
import { daily, monthMark } from "./use.ts";

interface ChartInput {
  kind: Kind;

  /** The day at the right edge. */
  end: number;

  /** The use of a day at the upper edge. */
  top: number;

  /** What `steps` drew. */
  filled: string;
  line: string;
  summary: string;
}

export const Chart = pattern((p: PatternState<ChartInput>) => ({
  [UI]: (
    <div>
      <div style="display:flex;justify-content:space-between;gap:1rem;font-size:0.875rem">
        <span style={MUTED}>{daily(p.top, p.kind)}</span>
        <span style={MUTED}>The line is the year before.</span>
      </div>
      <div style="display:grid;border-bottom:1px solid var(--cf-theme-color-text-muted)">
        <svg
          role="img"
          aria-label={p.summary}
          viewBox="0 0 364 150"
          width="100%"
        >
          <path
            d="M0 0.5H364M0 75H364"
            stroke="currentColor"
            stroke-opacity="0.2"
          />
          <path d={p.filled} fill={tint(p.kind)} fill-opacity="0.75" />
          <path
            d={p.line}
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
          />
        </svg>
      </div>
      <div
        aria-hidden="true"
        style={`position:relative;height:1.5rem;${SMALL};${MUTED}`}
      >
        {[1, 3, 5, 7, 9, 11].map((months) => {
          const mark = monthMark(p.end, months);
          return (
            <span
              style={`position:absolute;left:${mark.left}%;white-space:nowrap`}
            >
              {monthName(mark.month)}
            </span>
          );
        })}
      </div>
    </div>
  ),
}));
