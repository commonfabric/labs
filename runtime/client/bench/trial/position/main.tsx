/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  title: string;
  done: Default<boolean, false>;
}
interface State {
  items: Default<Item[], []>;
  count: Default<number, 0>;
}
const fill = handler<{ count: number }, State>((e, s) => {
  for (let i = 0; i < e.count; i++) {
    s.items.push({ title: `Item ${i}`, done: false });
  }
});
const bump = handler<void, State>((_, s) => {
  s.count = s.count + 1;
});
const toggle = handler<{ item: Item }, State>(({ item }, _s) => {
  item.done = !item.done;
});
export const Entry = pattern((s: PatternState<State>) => {
  const press = toggle(s);
  return {
    fill: fill(s),
    [UI]: (
      <main>
        <button type="button" onClick={bump(s)}>Press</button>
        <p>{`${s.count}`}</p>
        {s.items.map((item) => (
          <div>
            <button
              type="button"
              aria-label={{`Toggle ${item.title} ${s.items.indexOf(item)}`}}
              onClick={() => press({ item })}
            >
              {item.done ? "Done" : "Open"}
            </button>
            <span>{item.title}</span>
          </div>
        ))}
      </main>
    ),
  };
});
export default Entry;
