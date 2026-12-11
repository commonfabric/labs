import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Item {
  title: string;
  done: boolean;
}

interface State {
  items: PerSpace<LocalRelation<Item, "writer">>;
}

interface Add {
  title: string;
}

interface Check {
  id: string;
  done: boolean;
}

interface Visible {
  items: (Item & { $key: string })[];
}

interface Verbs {
  add: Verb<Add>;
  check: Verb<Check>;
}

type View = Visible & Verbs & { [UI]: unknown };

const add = handler<Add, State>((event, { items }, { issuer }) => {
  const title = event.title.trim();
  require(title !== "");
  items.putKey(compositeKey(issuer, requestId()), {
    title: title,
    done: false,
  });
});

const check = handler<Check, State>((event, { items }) => {
  const item = items.find((row) => rowKey(row) === event.id);
  require(item !== undefined);
  items.putKey(event.id, { title: item.title, done: event.done });
});

export default pattern<State, View>(({ items }) => ({
  items: items.toSorted((a, b) => compareRowKeys(a, b)).map((row) => ({
    $key: rowKey(row),
    title: row.title,
    done: row.done,
  })),
  add: add({ items }),
  check: check({ items }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section aria-label="Shared checklist">
      <h2>Shared checklist</h2>
      <form onSubmit={submit(verbs.add)}>
        <label>
          Item<cf-input name="title" aria-label="Item" required />
        </label>
        <button type="submit">Add</button>
      </form>
      <ol>
        {view.items.map((item) => (
          <li key={item.$key}>
            <span>{item.title}</span>
            <span>{item.done ? "Completed" : "Open"}</span>
            <button
              type="button"
              onClick={() => verbs.check({ id: item.$key, done: true })}
            >
              Done
            </button>
            <button
              type="button"
              onClick={() => verbs.check({ id: item.$key, done: false })}
            >
              Reopen
            </button>
          </li>
        ))}
      </ol>
    </section>
  )),
}));
