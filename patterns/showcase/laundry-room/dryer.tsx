/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The front of the dryer, which glows and blows warm air while it is in use. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { casing, clothes, dryerDrum, glow, noClothes, noGlow } from "./look.ts";

export const Dryer = pattern((s: PatternState<{ full: boolean }>) => ({
  [UI]: (
    <div style={casing}>
      <svg width="112" height="136" viewBox="0 0 112 136">
        <rect
          x="2"
          y="2"
          width="108"
          height="126"
          rx="12"
          fill="#12333a"
          stroke="#12333a"
          stroke-width="4"
        />
        <path d="M14 16 H66 M14 24 H50" stroke="#a9c9bf" stroke-width="3" />
        <circle cx="92" cy="20" r="7" fill="#ffcf33" />
        <circle cx="56" cy="80" r="40" fill="#a9c9bf" />
        <path
          d="M18 130 V134 M94 130 V134"
          stroke="#12333a"
          stroke-width="8"
        />
      </svg>
      <div style={dryerDrum}>
        <div style={s.full ? glow : noGlow} />
        <div style={s.full ? clothes : noClothes}>
          <svg width="60" height="60" viewBox="0 0 60 60">
            <path
              d="M12 26 L22 20 L27 24 L32 20 L42 27 L37 34 L34 32 L33 48 L18 46 L19 31 L15 33 Z"
              fill="#fdf3e0"
            />
            <path
              d="M16 14 Q20 8 24 13 T32 13 T40 12 M26 7 Q30 2 34 6 T42 6"
              fill="none"
              stroke="#ffffff"
              stroke-width="3"
              stroke-linecap="round"
            />
          </svg>
        </div>
      </div>
    </div>
  ),
}));
