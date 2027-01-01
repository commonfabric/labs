// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  title: string;
}
interface List {
  items: Default<Item[], []>;
}
const addItem = handler<{ title: string }, List>(({ title }, s) => {
  s.items.push({ title });
});
export const ListView = pattern((s: PatternState<List>) => {
  const add = addItem(s);
  return {
    [UI]: (
      <section>
        <button type="button" onClick={() => add({ title: "Milk" })}>
          Add milk
        </button>
        <button type="button" onClick={() => add({ title: "Bread" })}>
          Add bread
        </button>
        <button type="button" onClick={() => add({ title: "Eggs" })}>
          Add eggs
        </button>
        {s.items.map((item) => <p>{item.title}</p>)}
      </section>
    ),
  };
});
