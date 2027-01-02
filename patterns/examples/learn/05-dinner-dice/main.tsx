/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Rolls a die to decide which of six dinners to cook, at most three times an
 * evening.
 *
 * New here: constants at the top of the file, a random number in a handler, a
 * handler that refuses an action and says why, and `map`, which repeats a part
 * of the page for each entry of a list.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

/**
 * Constants name the fixed values of a pattern. They belong to the source:
 * nobody can change them on the page, and they are not stored. Each one holds
 * a number, a text or a flag.
 */
const FACES = 6;
const MAX_ROLLS = 3;
const DIE_COLOR = "#b23a22";

interface State {
  /** The face on top, from 1 to 6, or 0 before the first roll. */
  face: Default<number, 0>;

  /** Rolls used this evening. */
  rolls: Default<number, 0>;
}

/** The dinner that a face stands for, or an empty text before the first roll. */
function dinnerFor(face: number): string {
  switch (face) {
    case 1:
      return "Tomato pasta";
    case 2:
      return "Egg fried rice";
    case 3:
      return "Lentil soup";
    case 4:
      return "Shakshuka";
    case 5:
      return "Black bean tacos";
    case 6:
      return "Potato leek gratin";
    default:
      return "";
  }
}

/**
 * The third parameter of a handler is its context. `ctx.random()` gives a
 * number from 0 up to, but not including, 1. Only a handler can call it, because
 * a page has to show the same thing each time it is computed.
 */
const roll = handler<void, State>((_, s, ctx) => {
  // A `throw` refuses the action. Nothing changes, and the person who pressed
  // the button sees the message.
  if (s.rolls >= MAX_ROLLS) {
    throw new Error("Three rolls are enough. Cook the dinner on the die.");
  }
  if (s.face === 0) {
    s.face = 1 + Math.floor(ctx.random() * FACES);
  } else {
    // Going 1 to 5 faces further never lands on the same dinner again.
    const steps = 1 + Math.floor(ctx.random() * (FACES - 1));
    s.face = (s.face - 1 + steps) % FACES + 1;
  }
  s.rolls += 1;
});

const nextEvening = handler<void, State>((_, s) => {
  s.face = 0;
  s.rolls = 0;
});

function rollsLeft(rolls: number): string {
  const left = MAX_ROLLS - rolls;
  if (left === MAX_ROLLS) return "You get three rolls.";
  if (left > 1) return `Not in the mood? ${left} rolls left.`;
  if (left === 1) return "Not in the mood? One roll left.";
  return "That was the last roll. Time to cook.";
}

/** The dinner on top of the die stands out in the menu. */
function menuStyle(chosen: boolean): string {
  const look = chosen
    ? "font-weight:700;color:var(--cf-theme-color-primary);background-color:var(--cf-theme-color-primary-subtle)"
    : "color:var(--cf-theme-color-text-muted)";
  return `display:flex;gap:0.75rem;padding:0.5rem 0.75rem;border-radius:0.5rem;${look}`;
}

export default pattern((s: PatternState<State>) => {
  const dinner = dinnerFor(s.face);
  const hint = rollsLeft(s.rolls);
  return {
    face: s.face,
    dinner,
    hint,
    roll: roll(s),
    nextEvening: nextEvening(s),
    [TITLE]: "Dinner dice",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: DIE_COLOR, dark: "#ff9d85" } }}>
        <div style="display:grid;justify-items:center;gap:1rem;padding:2rem 1rem;text-align:center">
          <h1 style="margin:0;font-size:1.25rem">What do we cook tonight?</h1>
          <div
            style={`transform:rotate(${
              s.rolls * 360 - 8
            }deg);transition:transform 0.6s`}
          >
            <svg viewBox="0 0 120 120" width="150" height="150">
              <rect
                x="6"
                y="6"
                width="108"
                height="108"
                rx="24"
                fill={DIE_COLOR}
              />
              {s.face === 0 && (
                <path
                  d="M46 46 A14 14 0 1 1 66 59 Q60 62 60 72 M60 87 L60 87.1"
                  fill="none"
                  stroke="white"
                  stroke-width="9"
                  stroke-linecap="round"
                />
              )}
              {s.face % 2 === 1 && (
                <circle cx="60" cy="60" r="10" fill="white" />
              )}
              {s.face >= 2 && <circle cx="33" cy="33" r="10" fill="white" />}
              {s.face >= 2 && <circle cx="87" cy="87" r="10" fill="white" />}
              {s.face >= 4 && <circle cx="87" cy="33" r="10" fill="white" />}
              {s.face >= 4 && <circle cx="33" cy="87" r="10" fill="white" />}
              {s.face === 6 && <circle cx="33" cy="60" r="10" fill="white" />}
              {s.face === 6 && <circle cx="87" cy="60" r="10" fill="white" />}
            </svg>
          </div>
          <div role="status">
            <p style="margin:0;font-size:1.75rem;font-weight:700">
              {dinner === "" ? "Let the die decide" : dinner}
            </p>
            <p style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)">
              {hint}
            </p>
          </div>
          <cf-button
            color="primary"
            variant="solid"
            size="lg"
            onClick={roll(s)}
          >
            Roll the die
          </cf-button>
          {s.rolls > 0 && (
            <cf-button variant="ghost" onClick={nextEvening(s)}>
              Start the next evening
            </cf-button>
          )}
          <ol style="margin:0;padding:0;width:100%;max-width:20rem;text-align:left">
            {/* `map` shows one such element for each number in the list. */}
            {[1, 2, 3, 4, 5, 6].map((face) => (
              <li style={menuStyle(face === s.face)}>
                <span style="min-width:0.75rem">{face}</span>
                <span>{dinnerFor(face)}</span>
              </li>
            ))}
          </ol>
        </div>
      </cf-theme>
    ),
  };
});
