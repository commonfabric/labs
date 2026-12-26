// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  title: PerSpace<Default<string, "">>;
  place: PerSpace<Default<string, "">>;
  items: PerSpace<Default<{ name: string }[], []>>;
  draft: PerSession<Default<string, "">>;
  search: PerSession<Default<string, "">>;
};

const editTitle = handler<{ value: string }, Pick<State, "title">>(
  ({ value }, s) => {
    s.title = value;
  },
);

const editPlace = handler<{ value: string }, Pick<State, "place">>(
  ({ value }, s) => {
    s.place = value;
  },
);

const editDraft = handler<{ value: string }, Pick<State, "draft">>(
  ({ value }, s) => {
    s.draft = value;
  },
);

const editSearch = handler<{ value: string }, Pick<State, "search">>(
  ({ value }, s) => {
    s.search = value;
  },
);

const add = handler<void, Pick<State, "draft" | "items">>((_, s) => {
  if (s.draft) s.items.push({ name: s.draft });
  s.draft = "";
});

export default pattern((s: PatternState<State>) => {
  const addItem = add(s);
  return {
    addItem,
    [UI]: (
      <section>
        <h1>{s.title}</h1>
        <textarea
          aria-label="Title"
          value={s.title}
          onChange={editTitle(s)}
        />
        <h2>{s.place}</h2>
        <cf-input
          aria-label="Place"
          value={s.place}
          oncf-change={editPlace(s)}
        />
        <input aria-label="Item" value={s.draft} onChange={editDraft(s)} />
        <button type="button" onClick={addItem}>Add</button>
        <ul>{s.items.map((item) => <li>{item.name}</li>)}</ul>
        <input aria-label="Search" value={s.search} onInput={editSearch(s)} />
        <p>{s.search}</p>
      </section>
    ),
  };
});
