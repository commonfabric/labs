/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The score of one game between two sides. This is an instance of its own, so
 * that several tools can look at the same game.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  us: Default<number, 0>;
  them: Default<number, 0>;
}

const point = handler<{ forUs: boolean }, State>(({ forUs }, s) => {
  if (forUs) s.us = s.us + 1;
  else s.them = s.them + 1;
});

const restart = handler<void, State>((_, s) => {
  s.us = 0;
  s.them = 0;
});

/** What a tool can read of a game. */
export type GameRef = InstanceRef<{ us: number; them: number }>;

const SIDE =
  "display:grid;gap:0.25rem;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background:transparent;color:var(--cf-theme-color-text);font-size:0.9375rem;cursor:pointer";

export const Game = pattern((s: PatternState<State>) => ({
  us: s.us,
  them: s.them,
  [UI]: (
    <div style="display:grid;gap:0.5rem">
      <div style="display:grid;grid-template-columns:1fr 1fr;gap:0.5rem;text-align:center">
        <button
          type="button"
          aria-label={`Us, ${s.us}. Add a point.`}
          style={SIDE}
          onClick={() => point(s)({ forUs: true })}
        >
          <span>Us</span>
          <span style="font-size:2rem;font-weight:700">{s.us}</span>
        </button>
        <button
          type="button"
          aria-label={`Them, ${s.them}. Add a point.`}
          style={SIDE}
          onClick={() => point(s)({ forUs: false })}
        >
          <span>Them</span>
          <span style="font-size:2rem;font-weight:700">{s.them}</span>
        </button>
      </div>
      <cf-button size="sm" variant="ghost" onClick={restart(s)}>
        Start again
      </cf-button>
    </div>
  ),
}));
