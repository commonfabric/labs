import {
  handler,
  type Kept,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  childField,
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";
import {
  type Item,
  ItemReset,
  ItemToggle,
  reset,
  toggle,
} from "./writable-item.child.tsx";

interface Task extends Statement {
  title: string;
  done: boolean;
}

interface Board {
  items: PerSpace<LocalRelation<Task, "issuer", "issuer">>;
}

interface Verbs {
  add: Verb<{ title: string }>;
  toggle: Verb<{ id: string }>;
  reset: Verb<{ id: string }>;
  remove: Verb<{ id: string }>;
}

interface View {
  items: Kept<Item[]>;
}

const add = handler<{ title: string }, Board>(
  (event, { items }, { issuer }) => {
    items.putKey(compositeKey(issuer, requestId()), {
      title: event.title,
      done: false,
    });
  },
);

const remove = handler<{ id: string }, Board>((event, { items }) => {
  items.deleteKey(event.id);
});

export default pattern<Board, View & Verbs & { [UI]: unknown }>(
  ({ items }) => ({
    items: items.toSorted(compareRowKeys).map((row) => ({
      $key: rowKey(row),
      title: row.title,
      done: row.done,
    })),
    add: add({ items }),
    remove: remove({ items }),
    toggle: toggle({ completion: childField(items, "id", "done") }),
    reset: reset({ completion: childField(items, "id", "done") }),
    [UI]: template((view: View, verbs: Verbs) => (
      <section>
        <form onSubmit={submit(verbs.add)}>
          <label>
            Item<input name="title" required />
          </label>
          <button type="submit">Add</button>
        </form>
        <div aria-label="Completion controls">
          {view.items.map((item) => <ItemToggle item={item} key={item.$key} />)}
        </div>
        <div aria-label="Reset controls">
          {view.items.map((item) => <ItemReset item={item} key={item.$key} />)}
        </div>
      </section>
    )),
  }),
);
