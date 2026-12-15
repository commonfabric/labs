/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** The report holds the last checked value across rolls. */
type State = {
  /** Current face of the die. */
  value: Default<number, 1>;

  /** Snapshot taken by the Check value button. */
  report: Default<string, "">;
};

/** Converts one draw in `[0, 1)` to a face on a die with whole sides. */
function rollFace(draw: number, requested: number) {
  const count = Math.floor(requested);
  const sides = Number.isFinite(count) && count > 0 ? count : 6;
  return Math.floor(draw * sides) + 1;
}

const roll = handler<{ sides?: number }, State>((event, s, ctx) => {
  s.value = rollFace(ctx.random(), event.sides ?? 6);
});

const rollD20 = handler<void, State>((_, s, ctx) => {
  s.value = rollFace(ctx.random(), 20);
});

const check = handler<void, State>((_, s) => {
  s.report = `Current die value is ${s.value}`;
});

/** Rolls the chosen die and reports its value on request. */
export default pattern((s: PatternState<State>) => {
  const draw = roll(s);
  const face = String(s.value);
  return {
    name: "Dice Roller",
    value: s.value,
    face,
    roll: draw,
    something: { nested: "a secret surprise!" },
    [UI]: (
      <div>
        <cf-button onClick={() => draw({})}>Roll D6</cf-button>
        <cf-button onClick={rollD20(s)}>Roll D20</cf-button>
        <span id="dice-result" role="status" aria-label="Result">
          Current value: {face}
        </span>
        <cf-button onClick={check(s)}>Check value</cf-button>
        <span id="dice-report" role="status" aria-label="Report">
          {s.report}
        </span>
      </div>
    ),
  };
});
