/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The water at the top of the page, and how many new bottles it has brought. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

const Sea = pattern((s: PatternState<{ waiting: number }>) => ({
  [UI]: (
    <header style="display:grid;color:var(--cf-theme-color-primary)">
      <svg viewBox="0 0 600 190" width="100%" aria-hidden="true">
        <rect
          width="600"
          height="190"
          rx="24"
          fill="currentColor"
          opacity={0.1}
        />
        <circle
          cx="455"
          cy="104"
          r="46"
          fill="currentColor"
          opacity={0.22}
        />
        <path
          d="M0 104 H600 V190 H0 Z"
          fill="currentColor"
          opacity={0.16}
        />
        <path
          d="M0 128 q25 -14 50 0 t50 0 t50 0 t50 0 t50 0 t50 0 t50 0 t50 0 t50 0 t50 0 t50 0 t50 0 V190 H0 Z"
          fill="currentColor"
          opacity={0.25}
        />
        <g transform="translate(150 92) rotate(24)">
          <path
            d="M-9 -34 h18 v16 q15 7 15 22 v40 q0 8 -8 8 h-32 q-8 0 -8 -8 v-40 q0 -15 15 -22 Z"
            fill="currentColor"
            opacity={0.55}
          />
          <rect
            x="-7"
            y="-46"
            width="14"
            height="14"
            rx="3"
            fill="currentColor"
          />
        </g>
        <path
          d="M0 152 q30 -16 60 0 t60 0 t60 0 t60 0 t60 0 t60 0 t60 0 t60 0 t60 0 t60 0 V190 H0 Z"
          fill="currentColor"
          opacity={0.5}
        />
      </svg>
      <div style="padding:1rem 1.25rem;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)">
        <h1 style="margin:0;font-size:1.75rem">Message in a bottle</h1>
        <p role="status" style="margin:0.25rem 0 0">
          {s.waiting === 0
            ? "Nothing new has washed up for you."
            : s.waiting === 1
            ? "A new bottle has your name on it."
            : `${s.waiting} new bottles have your name on them.`}
        </p>
      </div>
    </header>
  ),
}));

export default Sea;
