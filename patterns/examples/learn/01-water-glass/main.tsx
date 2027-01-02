/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Counts today's glasses of water and shows them as a glass that fills.
 *
 * New here: a stored value with a default, handlers that change it, values
 * that the page derives from it, and a drawing that follows it.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

/** The page keeps the theme of its host and changes only this color. */
const tint = { accentColor: { light: "#2a7fb8", dark: "#7cc4ee" } };

/** What the pattern stores. Everything else on the page is derived from it. */
interface State {
  /** Glasses drunk so far. */
  glasses: Default<number, 0>;

  /** Glasses that make a good day. */
  goal: Default<number, 8>;
}

/** A handler is the only place where a stored value can change. */
const drink = handler<void, State>((_, s) => {
  s.glasses = s.glasses + 1;
});

const undo = handler<void, State>((_, s) => {
  if (s.glasses > 0) s.glasses = s.glasses - 1;
});

const startOver = handler<void, State>((_, s) => {
  s.glasses = 0;
});

/** The share of the goal that is reached, from 0 to 1. */
function share(glasses: number, goal: number): number {
  if (goal <= 0) return 1;
  return Math.min(1, glasses / goal);
}

function encouragement(glasses: number, goal: number): string {
  const left = goal - glasses;
  if (glasses === 0) return "The first glass is the easiest.";
  if (left > 1) return `${left} more to go.`;
  if (left === 1) return "One more to go.";
  return "That is enough for today. Well done.";
}

export default pattern((s: PatternState<State>) => {
  // The page computes these again whenever `glasses` or `goal` changes.
  const level = 176 * share(s.glasses, s.goal);
  const message = encouragement(s.glasses, s.goal);
  return {
    glasses: s.glasses,
    message,
    drink: drink(s),
    undo: undo(s),
    startOver: startOver(s),
    [TITLE]: "Water today",
    [UI]: (
      <cf-theme theme={tint}>
        <main style="display:grid;justify-items:center;gap:1rem;padding:2rem 1rem;text-align:center">
          <h1 style="margin:0;font-size:1.25rem">Water today</h1>
          <svg viewBox="0 0 160 220" width="160" height="220">
            <rect
              x="22"
              y={204 - level}
              width="116"
              height={level}
              fill="#6db8e3"
            />
            <path
              d="M14 12 L24 206 L136 206 L146 12"
              fill="none"
              stroke="currentColor"
              stroke-width="6"
              stroke-linejoin="round"
              stroke-linecap="round"
            />
          </svg>
          <p role="status" style="margin:0;font-size:1.5rem;font-weight:600">
            {s.glasses} of {s.goal} glasses
          </p>
          <p style="margin:0;color:var(--cf-theme-color-text-muted)">
            {message}
          </p>
          <cf-button
            color="primary"
            variant="solid"
            size="lg"
            onClick={drink(s)}
          >
            Drink a glass
          </cf-button>
          {s.glasses > 0 && (
            <div style="display:flex;gap:0.5rem">
              <cf-button variant="ghost" onClick={undo(s)}>Undo one</cf-button>
              <cf-button variant="ghost" onClick={startOver(s)}>
                Start a new day
              </cf-button>
            </div>
          )}
        </main>
      </cf-theme>
    ),
  };
});
