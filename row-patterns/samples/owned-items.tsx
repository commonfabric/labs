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
  childPattern,
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Task extends Statement {
  title: string;
  position: Integer;
  done: boolean;
}

interface Board {
  items: PerSpace<LocalRelation<Task, "issuer", "issuer">>;
}

interface ItemView {
  $key: string;
  title: string;
  done: boolean;
}

interface ButtonArgs {
  id: string;
  done: boolean;
}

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

const Item = childPattern(
  "setDone",
  "id",
  (item: ItemView, verbs: { setDone: Verb<{ done: boolean }> }) => (
    <article className="panel">
      <h3>{item.title}</h3>
      <p>{item.done ? "Completed" : "Open"}</p>
      <button type="button" onClick={() => verbs.setDone({ done: !item.done })}>
        {item.done ? "Reopen" : "Complete"}
      </button>
    </article>
  ),
);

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

const setDone = handler<ButtonArgs, Board>((event, { items }) => {
  items.putKey(event.id, {
    title: items.field(event.id, "title")!,
    position: items.field(event.id, "position")!,
    done: event.done,
  });
});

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
