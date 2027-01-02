/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A glass jar with one coin for each dollar, up to thirty-five. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

/**
 * The outlines of all coins as one path, in rows of five from the bottom. A path
 * has to begin with M, so an empty jar has the path "M0 0".
 */
function coinPath(coins: number): string {
  let path = "M0 0";
  for (let coin = 0; coin < coins; coin++) {
    const row = Math.floor(coin / 5);
    const left = 33 + (coin % 5) * 22 + (row % 2) * 6;
    const middle = 187 - row * 20;
    path += `M${left} ${middle} a10 10 0 1 0 20 0 a10 10 0 1 0 -20 0 `;
  }
  return path;
}

export const Jar = pattern((s: PatternState<{ cents: number }>) => {
  const coins = Math.max(0, Math.min(35, Math.ceil(s.cents / 100)));
  return {
    [UI]: (
      <svg
        viewBox="0 0 180 210"
        width="180"
        height="210"
        role="img"
        aria-label={`${coins} coins`}
      >
        <path
          d={coinPath(coins)}
          fill="#e9b949"
          stroke="#a87a18"
          stroke-width="2"
        />
        <path
          d="M52 14 V34 C30 42 22 54 22 74 V180 Q22 202 44 202 H136 Q158 202 158 180 V74 C158 54 150 42 128 34 V14"
          fill="none"
          stroke="currentColor"
          stroke-width="5"
          stroke-linejoin="round"
        />
        <path
          d="M46 12 H134"
          fill="none"
          stroke="currentColor"
          stroke-width="9"
          stroke-linecap="round"
        />
      </svg>
    ),
  };
});
