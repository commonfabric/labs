/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Says how much water the coffee in the bag needs, and leads through the pour:
 * what the scale should show, and when.
 *
 * Practice for level 1. Uses what 02, 03 and 05 show.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

const LAST_STEP = 4;
const LEAST_COFFEE = 5;
const MOST_COFFEE = 100;

/** Each open tab makes its own coffee. A reload starts with 18 grams again. */
interface State {
  /** What the person typed, which need not be a number. */
  coffee: PerSession<Default<string, "18">>;

  /** Grams of water for one gram of coffee. */
  ratio: PerSession<Default<number, 16>>;

  /** The step of the pour, from 1 to 4. */
  step: PerSession<Default<number, 1>>;
}

const typeCoffee = handler<{ value: string }, State>((event, s) => {
  s.coffee = event.value;
});

const chooseRatio = handler<{ ratio: number }, State>((event, s) => {
  s.ratio = event.ratio;
});

const nextStep = handler<void, State>((_, s) => {
  if (s.step < LAST_STEP) s.step = s.step + 1;
});

const startAgain = handler<void, State>((_, s) => {
  s.step = 1;
});

/** The grams in the text, or `undefined` if nobody could brew with them. */
function gramsIn(text: string): number | undefined {
  const grams = Number(text);
  return grams >= LEAST_COFFEE && grams <= MOST_COFFEE ? grams : undefined;
}

/** What the scale shows at the end of a step, counted from an empty cup. */
function waterAfter(step: number, coffee: number, ratio: number): number {
  if (step === 1) return Math.round(coffee * 2);
  if (step === 2) return Math.round(coffee * ratio * 0.6);
  return Math.round(coffee * ratio);
}

interface Step {
  /** Minutes and seconds since the first water. */
  start: string;
  task: string;
}

function stepOf(step: number): Step {
  switch (step) {
    case 1:
      return { start: "0:00", task: "Wet all the coffee, then let it bubble" };
    case 2:
      return { start: "0:45", task: "Pour in slow circles" };
    case 3:
      return { start: "1:15", task: "Pour the rest into the middle" };
    default:
      return { start: "3:00", task: "Take the filter off and drink" };
  }
}

function strengthOf(ratio: number): string {
  if (ratio === 15) return "Strong";
  return ratio === 16 ? "Balanced" : "Light";
}

/** The pot gets narrower toward the top, and so does the coffee in it. */
function coffeeInPot(step: number): string {
  const top = 142 - 14 * step;
  return `M40 146L${40 + 4 * step} ${top}L${120 - 4 * step} ${top}L120 146Z`;
}

function stepStyle(step: number, now: number): string {
  const look = step === now
    ? "border-color:var(--cf-theme-color-primary);font-weight:600"
    : "border-color:var(--cf-theme-color-border);color:var(--cf-theme-color-text-muted)";
  return `display:flex;gap:1rem;padding:0.75rem 1rem;border-left:4px solid;${look}`;
}

export default pattern((s: PatternState<State>) => {
  const coffee = gramsIn(s.coffee);
  const water = coffee === undefined
    ? undefined
    : waterAfter(LAST_STEP, coffee, s.ratio);
  const scale = coffee === undefined
    ? undefined
    : waterAfter(s.step, coffee, s.ratio);
  const pick = chooseRatio(s);
  return {
    water,
    scale,
    step: s.step,
    nextStep: nextStep(s),
    [TITLE]: "Coffee ratio",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#80502a", dark: "#e3b48c" } }}>
        <section style="display:flex;flex-wrap:wrap;justify-content:center;gap:2rem;padding:1.5rem 1rem">
          <div style="display:grid;gap:1rem;width:20rem;max-width:100%">
            <label style="display:flex;align-items:center;gap:0.5rem;font-size:1.125rem">
              <input
                aria-label="Grams of coffee"
                value={s.coffee}
                onInput={typeCoffee(s)}
                style="box-sizing:border-box;width:5rem;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:inherit;font-size:1.25rem;text-align:right"
              />
              grams of coffee left
            </label>
            <div
              role="group"
              aria-label="Strength"
              style="display:flex;gap:0.5rem"
            >
              {[15, 16, 17].map((ratio) => (
                <cf-button
                  color={s.ratio === ratio ? "primary" : "neutral"}
                  aria-label={strengthOf(ratio)}
                  aria-pressed={s.ratio === ratio}
                  onClick={() => pick({ ratio })}
                >
                  {strengthOf(ratio)}
                </cf-button>
              ))}
            </div>
            <p style="margin:0;font-size:1.25rem;font-weight:600">
              {water === undefined
                ? `Type a number from ${LEAST_COFFEE} to ${MOST_COFFEE}.`
                : `${water} g of water in all`}
            </p>
            <div style="display:grid;justify-items:center;color:var(--cf-theme-color-primary)">
              <svg viewBox="0 0 160 150" width="200" height="188">
                <path d="M30 10L130 10L94 66L66 66Z" fill="currentColor" />
                <path
                  d="M22 10L138 10M56 74L104 74"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="6"
                  stroke-linecap="round"
                />
                {/* The coffee in the pot rises with each step. */}
                <path d={coffeeInPot(s.step)} fill="currentColor" />
                <path
                  d="M58 80L40 142Q40 147 46 147L114 147Q120 147 120 142L102 80"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="4"
                  stroke-linejoin="round"
                />
              </svg>
              <div style="display:flex;justify-content:space-between;align-items:center;box-sizing:border-box;width:100%;padding:0.75rem 1.25rem;border-radius:0.75rem;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:var(--cf-theme-mono-font-family)">
                <span>{stepOf(s.step).start}</span>
                <strong role="status" style="font-size:2rem;white-space:nowrap">
                  {scale === undefined ? "--- g" : `${scale} g`}
                </strong>
              </div>
            </div>
            {/* On two sides, so that a double click never presses both. */}
            <div style="display:flex;justify-content:space-between;align-items:center;min-height:2.5rem">
              {coffee !== undefined && s.step < LAST_STEP && (
                <cf-button
                  color="primary"
                  variant="solid"
                  size="lg"
                  onClick={nextStep(s)}
                >
                  Next step
                </cf-button>
              )}
              {s.step > 1 && (
                <div style="margin-left:auto">
                  <cf-button color="neutral" onClick={startAgain(s)}>
                    Start again
                  </cf-button>
                </div>
              )}
            </div>
          </div>
          {coffee !== undefined && (
            <ol style="width:20rem;max-width:100%;margin:0;padding:0">
              {[1, 2, 3, 4].map((step) => (
                <li style={stepStyle(step, s.step)}>
                  <span style="flex-shrink:0;width:2.75rem">
                    {stepOf(step).start}
                  </span>
                  <span style="flex-grow:1">{stepOf(step).task}</span>
                  {step < LAST_STEP && (
                    <span style="white-space:nowrap">
                      {waterAfter(step, coffee, s.ratio)} g
                    </span>
                  )}
                </li>
              ))}
            </ol>
          )}
        </section>
      </cf-theme>
    ),
  };
});
