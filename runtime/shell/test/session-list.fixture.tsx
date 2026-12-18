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

interface Item {
  title: string;
}
interface List {
  items: Default<Item[], []>;
  minted: Default<number, 0>;
  addingTo?: PerSession<Item>;
  draft: PerSession<Default<string, "">>;
}
const edit = handler<{ detail: { value: string } }, List>(({ detail }, s) => {
  s.draft = detail.value;
});
const addItem = handler<{ title: string }, List>(({ title }, s) => {
  if (!title) throw new Error("Enter a title.");
  s.draft = "";
  s.minted += 1;
  s.items.push({ title });
});
export const ListView = pattern((s: PatternState<List>) => {
  const add = addItem(s);
  return {
    [UI]: (
      <section>
        <cf-input value={s.draft} oncf-input={edit(s)} />
        <span>{s.draft}</span>
        <button type="button" onClick={() => add({ title: s.draft })}>
          Add item
        </button>
        {s.items.map((item) => <p>{item.title}</p>)}
      </section>
    ),
  };
});
