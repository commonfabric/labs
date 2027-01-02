/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Counts anything: laps, eggs, cups of coffee. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  /** Comes from the tray. */
  name: string;
  count: Default<number, 0>;
}

const change = handler<{ by: number }, State>(({ by }, s) => {
  s.count = Math.max(0, s.count + by);
});

export const Counter = pattern((s: PatternState<State>) => ({
  count: s.count,
  [UI]: (
    <div style="display:flex;align-items:center;justify-content:center;gap:0.75rem">
      <cf-button
        size="lg"
        variant="outline"
        aria-label={`${s.name}: one less`}
        onClick={() => change(s)({ by: -1 })}
      >
        −
      </cf-button>
      <span style="min-width:3rem;text-align:center;font-size:2.5rem;font-weight:700">
        {s.count}
      </span>
      <cf-button
        size="lg"
        color="primary"
        variant="solid"
        aria-label={`${s.name}: one more`}
        onClick={() => change(s)({ by: 1 })}
      >
        +
      </cf-button>
    </div>
  ),
}));
