/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Lists fruit for everyone. Only the keeper of the shop sees the prices. */

import {
  type Confidential,
  type Default,
  handler,
  isRefused,
  pattern,
  type PatternState,
  type Principal,
  UI,
  type UserRole,
} from "@commonfabric/pattern-language";

type Fruit = {
  name: string;
  price: Confidential<number, readonly [UserRole<"keeper">]>;
};
type State = { keeper: Principal; fruits: Default<Fruit[], []> };

const add = handler<void, State>((_, s) => {
  s.fruits.push({ name: "Pear", price: 240 });
});
const lower = handler<void, State>((_, s) => {
  for (const fruit of s.fruits) fruit.price = 30;
});

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <main>
      <button type="button" onClick={add(s)}>Add</button>
      <button type="button" onClick={lower(s)}>Lower</button>
      <ul>
        {s.fruits.map((fruit) => (
          <li>
            <strong>{fruit.name}</strong> <span>{fruit.price}</span>{" "}
            <em>{fruit.price > 100 ? "expensive" : "cheap"}</em>{" "}
            <small>
              {isRefused(fruit.price) ? "Ask the keeper" : "For sale"}
            </small>
          </li>
        ))}
      </ul>
    </main>
  ),
}));
