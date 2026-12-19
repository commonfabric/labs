/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A configurable die with a shared result and a per-roll size override. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** The last roll, configured number of faces and caption. */
export type DiceRollerInput = {
  value: Default<number, 1>;
  sides: Default<number, 6>;
  label: Default<string, "Roll">;
};

function faceCount(sides: number): number {
  const faces = Math.floor(sides);
  return Number.isFinite(faces) && faces > 0 ? faces : 6;
}

const roll = handler<{ sides?: number }, DiceRollerInput>((event, s, ctx) => {
  const faces = faceCount(event.sides ?? s.sides);
  s.value = Math.floor(ctx.random() * faces) + 1;
});

/** Rolls the configured die when the caller omits the size. */
export const DiceRoller = pattern((s: PatternState<DiceRollerInput>) => {
  const draw = roll(s);
  const caption = `${s.label} (d${faceCount(s.sides)})`;
  return {
    name: `${s.label}: ${s.value}`,
    value: s.value,
    sides: s.sides,
    roll: draw,
    [UI]: (
      <section style="display:grid;justify-items:center;gap:0.5rem;padding:0.75rem">
        <div style="font-size:2.5rem;font-weight:bold;font-variant-numeric:tabular-nums">
          {s.value}
        </div>
        <button type="button" onClick={() => draw({})}>
          <span>{caption}</span> Roll
        </button>
      </section>
    ),
  };
});

export default DiceRoller;
