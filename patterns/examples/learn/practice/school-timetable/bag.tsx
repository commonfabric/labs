/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The top of the list for the bag, with a drawing that fills up. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";
import { HEADING, MUTED } from "./styles.ts";

interface BagInput {
  title: string;
  packed: number;
  total: number;
}

function height(packed: number, total: number): number {
  return total === 0 ? 0 : 56 * packed / total;
}

function count(packed: number, total: number): string {
  if (total === 0) return "Nothing to pack";
  return packed === total ? "All packed" : `${packed} of ${total} packed`;
}

export const Bag = pattern((p: PatternState<BagInput>) => ({
  [UI]: (
    <div style="display:flex;align-items:center;gap:1rem">
      <svg viewBox="0 0 96 104" width="72" height="78" aria-hidden="true">
        <path
          d="M34 20 V12 a8 8 0 0 1 8 -8 H54 a8 8 0 0 1 8 8 V20"
          fill="none"
          stroke="#7a4a1e"
          stroke-width="5"
        />
        <rect x="10" y="18" width="76" height="80" rx="16" fill="#f0c48c" />
        <rect
          x="14"
          y={92 - height(p.packed, p.total)}
          width="68"
          height={height(p.packed, p.total)}
          rx="8"
          fill="#d0543c"
        />
        <rect
          x="10"
          y="18"
          width="76"
          height="80"
          rx="16"
          fill="none"
          stroke="#7a4a1e"
          stroke-width="4"
        />
        <path d="M10 46 H86" stroke="#7a4a1e" stroke-width="4" />
        <rect x="40" y="40" width="16" height="14" rx="3" fill="#ffd24d" />
        {p.total > 0 && p.packed === p.total && (
          <path
            d="M32 72 L44 84 L66 62"
            fill="none"
            stroke="white"
            stroke-width="7"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        )}
      </svg>
      <div style="flex:1;min-width:0">
        <h2 style={HEADING}>{p.title}</h2>
        <span role="status" style={MUTED}>{count(p.packed, p.total)}</span>
      </div>
    </div>
  ),
}));
