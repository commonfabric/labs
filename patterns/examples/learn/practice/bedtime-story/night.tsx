/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The drawing above the book. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import type { Animal } from "./story.ts";

function furOf(animal: Animal): string {
  switch (animal) {
    case "hedgehog":
      return "#8a6248";
    case "fox":
      return "#d9713a";
    case "rabbit":
      return "#b9b3bd";
    case "bear":
      return "#7a5136";
  }
}

/** Ears, or the spines of the hedgehog, around a head at 0 0. */
function earsOf(animal: Animal): string {
  switch (animal) {
    case "hedgehog":
      return "M-38 14 L-46 2 L-36 -4 L-42 -18 L-29 -18 L-30 -34 L-17 -29 L-12 -44 L0 -34 L12 -44 L17 -29 L30 -34 L29 -18 L42 -18 L36 -4 L46 2 L38 14 Z";
    case "fox":
      return "M-30 -4 L-34 -46 L-4 -26 Z M30 -4 L34 -46 L4 -26 Z";
    case "rabbit":
      return "M-20 -18 Q-34 -70 -18 -74 Q-4 -72 -6 -22 Z M20 -18 Q34 -70 18 -74 Q4 -72 6 -22 Z";
    case "bear":
      return "M-36 -22 a13 13 0 1 1 20 -8 Z M36 -22 a13 13 0 1 0 -20 -8 Z";
  }
}

/**
 * The hero looks at the sky. Each page of tonight has lit a star there, up to
 * the twelve that the sky has.
 */
export const Night = pattern((
  s: PatternState<{ animal: Animal; stars: number; asleep: boolean }>,
) => ({
  [UI]: (
    <svg viewBox="0 0 640 230" width="100%" aria-hidden="true">
      <rect width="640" height="230" rx="16" fill="#1d2350" />
      <path
        d="M548 34 a34 34 0 1 0 26 52 a28 28 0 0 1 -26 -52 Z"
        fill="#ffe9ad"
      />
      {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map((n) => (
        <circle
          cx={40 + (n * 137) % 470}
          cy={26 + (n * 53) % 96}
          r={n < s.stars ? 5 : 1.5}
          fill={n < s.stars ? "#ffe9ad" : "#8790cf"}
        />
      ))}
      <path
        d="M0 176 Q150 128 330 168 T640 160 V214 Q640 230 624 230 H16 Q0 230 0 214 Z"
        fill="#33407e"
      />
      <path
        d="M0 206 Q190 172 380 200 T640 194 V214 Q640 230 624 230 H16 Q0 230 0 214 Z"
        fill="#46569c"
      />
      <g transform="translate(200 158)">
        <path d={earsOf(s.animal)} fill={furOf(s.animal)} />
        <circle
          cx="0"
          cy="0"
          r="33"
          fill={s.animal === "hedgehog" ? "#e7c9a4" : furOf(s.animal)}
        />
        <ellipse cx="0" cy="13" rx="15" ry="11" fill="#fbeedd" />
        <ellipse cx="0" cy="7" rx="5" ry="4" fill="#2b2030" />
        {s.asleep
          ? (
            <path
              d="M-19 -5 q6 6 12 0 M7 -5 q6 6 12 0"
              fill="none"
              stroke="#2b2030"
              strokeWidth="2.5"
              stroke-linecap="round"
            />
          )
          : (
            <g fill="#2b2030">
              <circle cx="-13" cy="-6" r="4" />
              <circle cx="13" cy="-6" r="4" />
            </g>
          )}
        <path
          d="M-58 76 V44 Q-58 26 -38 26 H38 Q58 26 58 44 V76 Z"
          fill="#c9576a"
        />
        <path
          d="M-58 50 H58 M-22 26 V76 M22 26 V76"
          stroke="#e58b97"
          strokeWidth="3"
        />
      </g>
    </svg>
  ),
}));
