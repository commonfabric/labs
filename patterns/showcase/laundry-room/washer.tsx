/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The front of a washing machine, with water in the drum while it is in use. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  casing,
  clothes,
  drained,
  drum,
  lampOff,
  lampOn,
  noClothes,
  water,
} from "./look.ts";

export const Washer = pattern((s: PatternState<{ full: boolean }>) => ({
  [UI]: (
    <div style={casing}>
      <svg width="112" height="136" viewBox="0 0 112 136">
        <rect
          x="2"
          y="2"
          width="108"
          height="126"
          rx="12"
          fill="#f6faf8"
          stroke="#12333a"
          stroke-width="4"
        />
        <path d="M4 34 H108" stroke="#12333a" stroke-width="3" />
        <rect x="14" y="13" width="34" height="13" rx="3" fill="#a9c9bf" />
        <circle
          cx="66"
          cy="20"
          r="7"
          fill="#ffffff"
          stroke="#12333a"
          stroke-width="3"
        />
        <path d="M66 20 V14" stroke="#12333a" stroke-width="3" />
        <circle cx="56" cy="80" r="40" fill="#a9c9bf" />
        <path
          d="M18 130 V134 M94 130 V134"
          stroke="#12333a"
          stroke-width="8"
        />
      </svg>
      <span style={s.full ? lampOn : lampOff} />
      <div style={drum}>
        <div style={s.full ? water : drained}>
          <svg width="60" height="60" viewBox="0 0 60 60">
            <path
              d="M0 6 Q8 0 15 6 T30 6 T45 6 T60 6 V60 H0 Z"
              fill="#2f8fb8"
            />
          </svg>
        </div>
        <div style={s.full ? clothes : noClothes}>
          <svg width="60" height="60" viewBox="0 0 60 60">
            <path
              d="M12 24 L22 18 L27 22 L32 18 L42 25 L37 32 L34 30 L33 46 L18 44 L19 29 L15 31 Z"
              fill="#f3c3b3"
            />
            <path
              d="M38 34 L48 37 L45 47 Q42 54 34 51 Q29 48 34 45 L37 44 Z"
              fill="#ffcf33"
            />
            <circle cx="14" cy="14" r="3" fill="#ffffff" />
            <circle cx="47" cy="18" r="4" fill="#ffffff" />
            <circle cx="40" cy="11" r="2" fill="#ffffff" />
          </svg>
        </div>
      </div>
    </div>
  ),
}));
