/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A die. Everybody who looks at the tray sees the same throw. */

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
  face: Default<number, 6>;
}

const roll = handler<void, State>((_, s, { random }) => {
  s.face = 1 + Math.floor(6 * random());
});

export const Dice = pattern((s: PatternState<State>) => {
  const two = s.face > 1;
  const four = s.face > 3;
  return {
    face: s.face,
    [UI]: (
      <button
        type="button"
        aria-label={`${s.name} shows ${s.face}. Roll again.`}
        style="display:grid;justify-items:center;gap:0.5rem;padding:0;border:0;background:transparent;color:var(--cf-theme-color-primary);cursor:pointer"
        onClick={roll(s)}
      >
        <svg viewBox="0 0 100 100" width="96" height="96" aria-hidden="true">
          <rect
            x="4"
            y="4"
            width="92"
            height="92"
            rx="18"
            fill="none"
            stroke="currentColor"
            stroke-width="5"
          />
          {s.face % 2 === 1 && (
            <circle cx="50" cy="50" r="9" fill="currentColor" />
          )}
          {two && <circle cx="27" cy="27" r="9" fill="currentColor" />}
          {two && <circle cx="73" cy="73" r="9" fill="currentColor" />}
          {four && <circle cx="73" cy="27" r="9" fill="currentColor" />}
          {four && <circle cx="27" cy="73" r="9" fill="currentColor" />}
          {s.face === 6 && <circle cx="27" cy="50" r="9" fill="currentColor" />}
          {s.face === 6 && <circle cx="73" cy="50" r="9" fill="currentColor" />}
        </svg>
        <span style="font-size:0.875rem">Roll</span>
      </button>
    ),
  };
});
