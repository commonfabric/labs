import {
  handler,
  type Kept,
  pattern,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

import {
  type Board,
  type ButtonArgs,
  Item,
  type ItemView,
  setDone,
} from "./owned-item.child.tsx";

interface Move {
  id: string;
}

interface Verbs {
  add: Verb<{ title: string }>;
  move: Verb<Move>;
  setDone: Verb<ButtonArgs>;
}

interface Visible {
  items: Kept<ItemView[]>;
}

const add = handler<{ title: string }, Board>(
  (event, { items }, { issuer }) => {
    const title = event.title.trim();
    require(title !== "");
    items.putKey(compositeKey(issuer, requestId()), {
      title: title,
      position: 0,
      done: false,
    });
  },
);

const move = handler<Move, Board>((event, { items }) => {
  items.putKey(event.id, {
    title: items.field(event.id, "title")!,
    position: items.field(event.id, "position")! + 1,
    done: items.field(event.id, "done")!,
  });
});

export default pattern<Board, Visible & Verbs & { [UI]: unknown }>((
  { items },
) => ({
  items: items.toSorted((a, b) =>
    (b.position - a.position) || compareRowKeys(a, b)
  ).map((item) => ({ $key: rowKey(item), title: item.title, done: item.done })),
  add: add({ items }),
  setDone: setDone({ items }),
  move: move({ items }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section>
      <form onSubmit={submit(verbs.add)}>
        <label>
          Item<input name="title" required />
        </label>
        <button type="submit">Add</button>
      </form>
      <div aria-label="Items">
        {view.items.map((item) => <Item key={item.$key} item={item} />)}
      </div>
      <div aria-label="Ordering">
        {view.items.map((item) => (
          <button
            key={item.$key}
            type="button"
            onClick={() => verbs.move({ id: item.$key })}
          >
            {"Move " + item.title}
          </button>
        ))}
      </div>
    </section>
  )),
}));
