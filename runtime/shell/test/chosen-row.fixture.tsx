// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

interface Flower {
  name: string;
  watered: Default<boolean, false>;
}
interface Garden {
  flowers: Default<Flower[], []>;
  chosen?: PerSession<Flower>;
}
const plant = handler<void, Garden>((_, s) => {
  s.flowers.push({ name: "Tulip" });
});
/** Reads the stored list, so only the server can run it. */
const choose = handler<{ flower: Flower }, Garden>(({ flower }, s) => {
  if (s.flowers.includes(flower)) s.chosen = flower;
});
const water = handler<void, Garden>((_, s) => {
  if (s.chosen === undefined) throw new Error("Choose a flower first.");
  s.chosen.watered = true;
});

export default pattern((s: PatternState<Garden>) => ({
  [UI]: (
    <section>
      <button type="button" onClick={plant(s)}>Plant</button>
      <button type="button" onClick={water(s)}>Water</button>
      {s.flowers.map((flower) => (
        <div>
          <p>{flower.name}{flower.watered ? ", watered" : ""}</p>
          <button
            type="button"
            aria-pressed={s.chosen === flower}
            onClick={() => choose(s)({ flower })}
          >
            Choose
          </button>
        </div>
      ))}
    </section>
  ),
}));
