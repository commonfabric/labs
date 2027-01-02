/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The top of the page: a cake with a candle for each wish, up to twelve. It counts only the wishes,
 * which everybody can see, and knows nothing of the promises.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { quiet } from "./styles.ts";

interface CakeInput {
  /** Of the person who wishes, or "". */
  name: string;
  candles: number;
}

export const Cake = pattern((p: PatternState<CakeInput>) => {
  const shown = Math.min(p.candles, 12);
  return {
    [UI]: (
      <header style="display:grid;justify-items:center;gap:0.5rem;text-align:center">
        <div style="width:100%;max-width:22rem">
          <svg
            viewBox="0 0 320 170"
            width="100%"
            role="img"
            aria-label="A birthday cake"
          >
            <path
              d="M0 6 Q80 34 160 14 T320 10"
              fill="none"
              stroke="#8a8a8a"
              stroke-width="2"
            />
            <path d="M14 11 l26 7 l-16 22 Z" fill="#e8705a" />
            <path d="M52 21 l28 2 l-14 23 Z" fill="#f0ba32" />
            <path d="M94 23 l27 -3 l-11 25 Z" fill="#26acb0" />
            <path d="M200 7 l26 -1 l-13 24 Z" fill="#d65ca0" />
            <path d="M240 5 l27 1 l-15 24 Z" fill="#4faa5c" />
            <path d="M280 7 l27 2 l-16 23 Z" fill="#8768d6" />
            {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map((place) =>
              place < shown && (
                <g
                  transform={`translate(${
                    160 + (place - (shown - 1) / 2) * 15
                  } 0)`}
                >
                  <rect x="-3" y="66" width="6" height="28" fill="#4a90d9" />
                  <path
                    d="M0 46 C6 54 5 62 0 63 C-5 62 -6 54 0 46 Z"
                    fill="#f5a623"
                  />
                </g>
              )
            )}
            <ellipse cx="160" cy="158" rx="130" ry="9" fill="#b9b3ad" />
            <rect
              x="52"
              y="92"
              width="216"
              height="64"
              rx="12"
              fill="#f0c9a0"
            />
            <rect x="52" y="122" width="216" height="9" fill="#c2477f" />
            <path
              d="M52 104 a12 12 0 0 1 12 -12 h192 a12 12 0 0 1 12 12 v4 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 a12 12 0 0 1 -24 0 Z"
              fill="#e8689f"
            />
          </svg>
        </div>
        <h1 style="margin:0;font-size:2rem;line-height:1.15;overflow-wrap:anywhere">
          {p.name === "" ? "Birthday wishes" : `${p.name}’s birthday wishes`}
        </h1>
        <p style={quiet}>Each wish lights a candle on the cake.</p>
      </header>
    ),
  };
});
