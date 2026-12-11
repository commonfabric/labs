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
  Card,
  type ItemView,
  setDone,
} from "./occurrence-card.child.tsx";

interface Manage {
  id: string;
}

interface Visibility extends Manage {
  visible: boolean;
}

interface Visible {
  shown: Kept<ItemView[]>;
  items: ItemView[];
}

interface Verbs {
  add: Verb<{ title: string }>;
  move: Verb<Manage>;
  remove: Verb<Manage>;
  setVisible: Verb<Visibility>;
  setDone: Verb<ButtonArgs>;
}

const add = handler<{ title: string }, Pick<Board, "items">>(
  (event, { items }, { issuer }) => {
    const title = event.title.trim();
    require(title !== "");
    items.putKey(compositeKey(issuer, requestId()), {
      title: title,
      position: 0,
      visible: true,
    });
  },
);

const move = handler<Manage, Pick<Board, "items">>((event, { items }) => {
  items.putKey(event.id, {
    title: items.field(event.id, "title")!,
    position: items.field(event.id, "position")! + 1,
    visible: items.field(event.id, "visible")!,
  });
});

const setVisible = handler<Visibility, Pick<Board, "items">>(
  (event, { items }) => {
    items.putKey(event.id, {
      title: items.field(event.id, "title")!,
      position: items.field(event.id, "position")!,
      visible: event.visible,
    });
  },
);

const remove = handler<Manage, Pick<Board, "items">>((event, { items }) => {
  items.deleteKey(event.id);
});

export default pattern<Board, Visible & Verbs & { [UI]: unknown }>((
  { items, progress },
) => ({
  shown: items.filter((item) => item.visible === true).toSorted((a, b) =>
    (b.position - a.position) || compareRowKeys(a, b)
  ).map((item) => ({ $key: rowKey(item), title: item.title })),
  items: items.toSorted(compareRowKeys).map((item) => ({
    $key: rowKey(item),
    title: item.title,
  })),
  add: add({ items }),
  move: move({ items }),
  remove: remove({ items }),
  setVisible: setVisible({ items }),
  setDone: setDone({ progress }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section>
      <form onSubmit={submit(verbs.add)}>
        <label>
          Item<input name="title" required />
        </label>
        <button type="submit">Add</button>
      </form>
      <div aria-label="Items">
        {view.shown.map((item) => <Card key={item.$key} item={item} />)}
      </div>
      <div aria-label="Ordering">
        {view.items.map((item) => (
          <div key={item.$key}>
            <button type="button" onClick={() => verbs.move({ id: item.$key })}>
              {"Move " + item.title}
            </button>
            <button
              type="button"
              onClick={() => verbs.remove({ id: item.$key })}
            >
              {"Remove " + item.title}
            </button>
            <button
              type="button"
              onClick={() =>
                verbs.setVisible({ id: item.$key, visible: false })}
            >
              {"Hide " + item.title}
            </button>
            <button
              type="button"
              onClick={() => verbs.setVisible({ id: item.$key, visible: true })}
            >
              {"Show " + item.title}
            </button>
          </div>
        ))}
      </div>
    </section>
  )),
}));
