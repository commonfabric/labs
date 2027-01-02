/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Draws a cake with the card and the box that are finished so far. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export type Flavor = "lemon" | "chocolate" | "raspberry" | "pistachio";

function spongeColor(flavor: Flavor): string {
  switch (flavor) {
    case "lemon":
      return "#f0cf73";
    case "chocolate":
      return "#7a4a30";
    case "raspberry":
      return "#e9b48c";
    case "pistachio":
      return "#b7bf72";
  }
}

function icingColor(flavor: Flavor): string {
  switch (flavor) {
    case "lemon":
      return "#fff3b8";
    case "chocolate":
      return "#3f2418";
    case "raspberry":
      return "#e0537b";
    case "pistachio":
      return "#8fb56a";
  }
}

function toppingColor(flavor: Flavor): string {
  switch (flavor) {
    case "lemon":
      return "#e8ae12";
    case "chocolate":
      return "#f4e3cf";
    case "raspberry":
      return "#b3123f";
    case "pistachio":
      return "#5d7f3a";
  }
}

interface Look {
  flavor: Flavor;
  iced: boolean;
  card: boolean;
  box: boolean;
}

export const Cake = pattern((c: PatternState<Look>) => ({
  [UI]: (
    <svg viewBox="0 0 120 110" width="120" height="110" aria-hidden="true">
      <ellipse cx="60" cy="98" rx="52" ry="7" fill="#9a8f86" opacity="0.35" />
      {c.box && (
        <g>
          <rect x="8" y="20" width="104" height="78" rx="4" fill="#f3b6c6" />
          <path d="M8 36 H112" stroke="#c2587a" strokeWidth="3" />
        </g>
      )}
      {!c.iced && (
        <g>
          <path d="M84 52 L104 14" stroke="#b98a5a" strokeWidth="6" />
          <path d="M18 50 H102 Q98 96 60 96 Q22 96 18 50 Z" fill="#7fa6b5" />
          <ellipse cx="60" cy="50" rx="42" ry="10" fill="#5f8797" />
          <ellipse cx="60" cy="52" rx="36" ry="7" fill={icingColor(c.flavor)} />
        </g>
      )}
      {c.iced && (
        <g>
          <rect
            x="20"
            y="42"
            width="80"
            height="54"
            rx="7"
            fill={spongeColor(c.flavor)}
          />
          <rect x="20" y="66" width="80" height="6" fill="#fff8ec" />
          <path
            d="M18 46 Q18 34 30 34 H90 Q102 34 102 46 V58 Q102 64 97 64 Q92 64 92 58 Q92 54 87 54 Q82 54 82 60 V68 Q82 74 77 74 Q72 74 72 68 V60 Q72 54 66 54 Q60 54 60 60 Q60 66 55 66 Q50 66 50 60 Q50 54 44 54 Q38 54 38 62 V70 Q38 75 33 75 Q28 75 28 70 V60 Q28 56 23 56 Q18 56 18 50 Z"
            fill={icingColor(c.flavor)}
          />
          <circle cx="40" cy="29" r="6" fill={toppingColor(c.flavor)} />
          <circle cx="60" cy="29" r="6" fill={toppingColor(c.flavor)} />
          <circle cx="80" cy="29" r="6" fill={toppingColor(c.flavor)} />
        </g>
      )}
      {c.card && (
        <g transform="rotate(8 98 82)">
          <rect
            x="82"
            y="66"
            width="34"
            height="30"
            rx="2"
            fill="#fffdf6"
            stroke="#8d7f72"
            strokeWidth="1.5"
          />
          <path
            d="M99 90 L89 80 Q87 73 93 72 Q97 72 99 77 Q101 72 105 72 Q111 73 109 80 Z"
            fill="#c2587a"
          />
        </g>
      )}
    </svg>
  ),
}));
