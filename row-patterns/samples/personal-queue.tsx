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
  setDone as completeItem,
} from "./owned-item.child.tsx";

interface Verbs {
  add: Verb<{ title: string }>;
  finishItem: Verb<ButtonArgs>;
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

export default pattern<Board, Visible & Verbs & { [UI]: unknown }>((
  { items },
) => ({
  items: items.toSorted((a, b) =>
    (b.position - a.position) || compareRowKeys(a, b)
  ).map((item) => ({ $key: rowKey(item), title: item.title, done: item.done })),
  add: add({ items }),
  finishItem: completeItem({ items }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section>
      <h2>Personal queue</h2>
      <form onSubmit={submit(verbs.add)}>
        <label>
          Item<input name="title" required />
        </label>
        <button type="submit">Add</button>
      </form>
      <div aria-label="Items">
        {view.items.map((item) => <Item key={item.$key} item={item} />)}
      </div>
    </section>
  )),
}));
