/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The cat in the kitchen: asleep after a meal, or awake beside an empty bowl.
 * The window shows whether it is day or night.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { chest, coat, type Fur, stripes } from "./fur.ts";

interface CatInput {
  fed: boolean;
  night: boolean;
  fur: Fur;

  /** What a screen reader says about the drawing. */
  label: string;
}

export const Cat = pattern((s: PatternState<CatInput>) => {
  const fur = coat(s.fur);
  const line = stripes(s.fur);
  const pale = chest(s.fur);
  return {
    [UI]: (
      <div style="display:flex;border-radius:1rem;overflow:hidden">
        <svg viewBox="0 0 320 180" width="100%" role="img" aria-label={s.label}>
          <rect
            width="320"
            height="180"
            fill={s.night ? "#56608f" : "#f8dcb4"}
          />
          <rect
            y="134"
            width="320"
            height="46"
            fill={s.night ? "#3f3a5c" : "#d79f70"}
          />
          <rect
            x="22"
            y="18"
            width="70"
            height="76"
            rx="4"
            fill={s.night ? "#1d2347" : "#a9dcee"}
          />
          <circle
            cx="68"
            cy="42"
            r="11"
            fill={s.night ? "#f6efc9" : "#ffd24d"}
          />
          <path d="M57 18 V94 M22 56 H92" stroke="#ffffff" stroke-width="4" />
          <rect x="16" y="92" width="82" height="7" rx="2" fill="#ffffff" />

          {s.fed && (
            <g>
              <ellipse cx="164" cy="152" rx="82" ry="17" fill="#4f8a8b" />
              <ellipse cx="164" cy="147" rx="76" ry="13" fill="#6fb0ae" />
              <path
                d="M98 146 C98 104 134 84 172 84 C212 84 234 112 232 142 C231 150 222 152 210 152 H112 C102 152 98 150 98 146 Z"
                fill={fur}
              />
              <path
                d="M160 86 q6 12 2 24 M180 85 q8 12 5 25 M200 92 q8 11 6 23"
                fill="none"
                stroke={line}
                stroke-width="5"
                stroke-linecap="round"
              />
              <path
                d="M224 138 C214 156 176 154 146 148"
                fill="none"
                stroke={line}
                stroke-width="15"
                stroke-linecap="round"
              />
              <path
                d="M92 112 L90 84 L110 97 Z M142 110 L146 83 L125 96 Z"
                fill={fur}
              />
              <path
                d="M96 104 L95 92 L105 99 Z M138 103 L141 91 L130 98 Z"
                fill="#f0a9a0"
              />
              <ellipse cx="117" cy="122" rx="30" ry="26" fill={fur} />
              <ellipse cx="117" cy="133" rx="14" ry="9" fill={pale} />
              <path
                d="M98 121 q6 5 12 0 M124 121 q6 5 12 0 M117 132 v3 M110 135 q4 4 7 0 q3 4 7 0"
                fill="none"
                stroke="#3a2a25"
                stroke-width="2.2"
                stroke-linecap="round"
              />
              <path d="M113 128 h8 l-4 4 Z" fill="#e0807c" />
            </g>
          )}

          {!s.fed && (
            <g>
              <path
                d="M192 150 C232 156 238 122 222 104"
                fill="none"
                stroke={line}
                stroke-width="13"
                stroke-linecap="round"
              />
              <path
                d="M126 160 C120 120 140 88 164 88 C188 88 208 120 202 160 Z"
                fill={fur}
              />
              <ellipse cx="164" cy="126" rx="15" ry="24" fill={pale} />
              <ellipse cx="149" cy="160" rx="14" ry="8" fill={pale} />
              <ellipse cx="179" cy="160" rx="14" ry="8" fill={pale} />
              <path
                d="M132 64 L132 26 L158 44 Z M196 64 L196 26 L170 44 Z"
                fill={fur}
              />
              <path
                d="M138 54 L138 37 L150 46 Z M190 54 L190 37 L178 46 Z"
                fill="#f0a9a0"
              />
              <ellipse cx="164" cy="70" rx="36" ry="30" fill={fur} />
              <path
                d="M164 42 v11 M153 44 l3 10 M175 44 l-3 10"
                stroke={line}
                stroke-width="4"
                stroke-linecap="round"
              />
              <ellipse cx="164" cy="85" rx="15" ry="10" fill={pale} />
              <ellipse cx="150" cy="69" rx="9" ry="10" fill="#fdf6d8" />
              <ellipse cx="178" cy="69" rx="9" ry="10" fill="#fdf6d8" />
              <ellipse cx="153" cy="71" rx="5" ry="7" fill="#26201f" />
              <ellipse cx="181" cy="71" rx="5" ry="7" fill="#26201f" />
              <path d="M160 80 h8 l-4 5 Z" fill="#e0807c" />
              <path
                d="M164 85 v3 M156 90 q5 3 8 -2 q3 5 8 2"
                fill="none"
                stroke="#3a2a25"
                stroke-width="2"
                stroke-linecap="round"
              />
            </g>
          )}

          <path
            d="M250 160 q0 -14 24 -14 q24 0 24 14 Z"
            fill={s.fed ? "#9a6138" : "none"}
          />
          <ellipse
            cx="274"
            cy="156"
            rx="28"
            ry="6"
            fill={s.fed ? "#9a6138" : "#8d3e38"}
          />
          <path d="M244 156 h60 l-7 18 h-46 Z" fill="#cf5c50" />
        </svg>
      </div>
    ),
  };
});
