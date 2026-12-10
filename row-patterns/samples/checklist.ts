import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  rowKey,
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

interface View {
  items: (Item & { $key: string })[];
  add: Verb<Add>;
  check: Verb<Check>;
}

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
}));
