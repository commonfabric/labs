/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The latest weight, and all as a curve, with an example until somebody enters the first. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { dateText, shortDate } from "./clock.ts";
import type { Weight } from "./rows.ts";
import { QUIET } from "./styles.ts";
import { change, curve, exampleWeights, kg, scaleOf } from "./weight.ts";

interface CurveInput {
  weights: Weight[];
  today: string;
}

export const Curve = pattern((s: PatternState<CurveInput>) => {
  // Days that are written like "2027-01-23" sort correctly as texts. A weight a
  // week fills the curve with more than a year.
  const weights = s.weights
    .toSorted((a, b) => a.day < b.day ? -1 : a.day > b.day ? 1 : 0)
    .slice(-60);
  const points = weights.length === 0
    ? exampleWeights(s.today)
    : weights.map((w) => ({ day: w.day, grams: w.grams }));
  const scale = scaleOf(points);
  const newest = weights.at(-1);
  // Two people can weigh the cat on one day, so compare with an earlier one.
  const before = weights.filter((w) => w.day < (newest?.day ?? "")).at(-1);
  const first = points[0]?.day ?? s.today;
  const end = points.at(-1)?.day ?? s.today;
  return {
    [UI]: (
      <div style="display:grid;gap:0.75rem">
        {newest === undefined && (
          <p style={QUIET}>An example. Your first weight replaces it.</p>
        )}
        {newest !== undefined && (
          <p role="status" aria-label="Weight now" style="margin:0">
            <strong style="font-size:1.5rem">{kg(newest.grams)}</strong>{" "}
            {before === undefined
              ? `on ${dateText(newest.day)}`
              : change(newest.grams, before.grams, dateText(before.day))}
          </p>
        )}
        <div style="display:grid;grid-template-columns:3.5rem minmax(0, 1fr);font-size:0.75rem">
          <div style="display:flex;flex-direction:column;justify-content:space-between">
            <span>{kg(scale.high)}</span>
            <span>{kg((scale.high + scale.low) / 2)}</span>
            <span>{kg(scale.low)}</span>
          </div>
          <svg
            viewBox="0 -6 300 112"
            width="100%"
            role="img"
            aria-label={`Curve of ${points.length} weights`}
          >
            <path
              d="M0 0 H300 M0 50 H300 M0 100 H300"
              stroke="currentColor"
              stroke-width="0.5"
              opacity={0.3}
            />
            <path
              d={curve(points, false)}
              fill="none"
              stroke="#cf7434"
              stroke-width="2.5"
              stroke-linejoin="round"
              opacity={weights.length === 0 ? 0.5 : 1}
            />
            <path
              d={curve(points, true)}
              fill="none"
              stroke="#cf7434"
              stroke-width="7"
              stroke-linecap="round"
              opacity={weights.length === 0 ? 0.5 : 1}
            />
          </svg>
          <span />
          <div style="display:flex;flex-wrap:wrap;justify-content:space-between">
            <span>{shortDate(first)}</span>
            {end !== first && <span>{shortDate(end)}</span>}
          </div>
        </div>
      </div>
    ),
  };
});
