/** Exercises the same role-dependent controls in the native runner and the shell. */

import {
  type Default,
  guest,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  items: Default<{ id: string }[], []>;
  selected: PerSpace<Default<string, "none">>;
  draft: PerSession<Default<string, "none">>;
}

interface Contract {
  inputs: { editable: boolean };
}

const Guest = guest<Contract>({
  document: "./index.html",
  script: "./guest.js",
});
const add = handler<void, State>((_, s) => {
  s.items.push({ id: "pear" });
});
const select = handler<{ id: string }, State>(({ id }, s) => {
  s.selected = id;
  s.draft = id;
});
const remove = handler<{ id: string }, State>(({ id }, s) => {
  const item = s.items.find((item) => item.id === id);
  if (item !== undefined) s.items.remove(item);
});

export default pattern((s: PatternState<State>) => {
  const editable = myRole() === "owner" || myRole() === "writer";
  const choose = select(s);
  return {
    selected: s.selected,
    draft: s.draft,
    count: s.items.length,
    [UI]: (
      <div>
        <Guest editable={editable} />
        <p>Selected {s.selected}</p>
        <p>Draft {s.draft}</p>
        <p>Items {s.items.length}</p>
        <button type="button" onClick={add(s)}>Add</button>
        {s.items.map((item) => (
          <div>
            {editable && (
              <button
                type="button"
                onClick={() => choose({ id: item.id })}
              >
                Choose
              </button>
            )}
            <button
              type="button"
              disabled={!editable}
              onClick={() => remove(s)({ id: item.id })}
            >
              Remove
            </button>
          </div>
        ))}
      </div>
    ),
  };
});
