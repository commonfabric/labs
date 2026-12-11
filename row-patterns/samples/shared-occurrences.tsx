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
  type LocalRelation,
  requestId,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Item extends Statement {
  title: string;
}

interface Progress extends Statement {
  ownerId: string;
  done: boolean;
  seenTitle: string;
}

interface Board {
  items: PerSpace<LocalRelation<Item, "issuer">>;
  progress: PerSpace<LocalRelation<Progress, "issuer", "issuer">>;
}

interface ItemView {
  $key: string;
  title: string;
}

interface Manage {
  id: string;
}

interface Mark extends Manage {
  done: boolean;
}

interface Edit extends Manage {
  title: string;
}

interface Visible {
  shown: Kept<ItemView[]>;
}

interface Verbs {
  add: Verb<{ title: string }>;
  rename: Verb<Edit>;
  remove: Verb<Manage>;
  setDone: Verb<Mark>;
}

const add = handler<{ title: string }, Pick<Board, "items">>(
  (event, { items }, { issuer }) => {
    items.putKey(compositeKey(issuer, requestId()), { title: event.title });
  },
);

const rename = handler<Edit, Pick<Board, "items">>((event, { items }) => {
  items.putKey(event.id, { title: event.title });
});

const remove = handler<Manage, Pick<Board, "items">>((event, { items }) => {
  items.deleteKey(event.id);
});

const setDone = handler<Mark, Board>(
  (event, { items, progress }, { issuer }) => {
    progress.putKey(compositeKey(issuer, event.id), {
      ownerId: event.id,
      done: event.done,
      seenTitle: items.field(event.id, "title")!,
    });
  },
);

const Card = childPattern(
  setDone,
  "id",
  (
    item: ItemView & { done: boolean; seenTitle: string },
    verbs: { setDone: Verb<{ done: boolean }> },
  ) => (
    <article>
      <h3>{item.title}</h3>
      <p>{item.done ? "Completed" : "Open"}</p>
      <p>{item.seenTitle}</p>
      <button type="button" onClick={() => verbs.setDone({ done: !item.done })}>
        {item.done ? "Reopen" : "Complete"}
      </button>
    </article>
  ),
  {
    relation: "progress",
    defaults: { done: false, seenTitle: "" },
    perUser: true,
  },
);

export default pattern<Board, Visible & Verbs & { [UI]: unknown }>((
  { items, progress },
) => ({
  shown: items.toSorted(compareRowKeys).map((item) => ({
    $key: rowKey(item),
    title: item.title,
  })),
  add: add({ items }),
  rename: rename({ items }),
  remove: remove({ items }),
  setDone: setDone({ items, progress }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section>
      <form onSubmit={submit(verbs.add)}>
        <label>
          Item<input name="title" required />
        </label>
        <button type="submit">Add</button>
      </form>
      {view.shown.map((item) => <Card key={item.$key} item={item} />)}
    </section>
  )),
}));
