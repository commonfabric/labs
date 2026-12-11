import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  exportReference,
  type Integer,
  type LocalRelation,
  requestId,
  require,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Order {
  number: Integer;
  title: string;
}

interface Change {
  id: string;
  number: Integer;
  priorTitle: string;
  nextTitle: string;
}

interface Renumber extends Change {
  nextNumber: Integer;
}

interface State {
  orders: PerSpace<LocalRelation<Order, "writer">>;
}

interface Output {
  orders: (Order & { $key: string })[];
  file: Verb<Order>;
  check: Verb<Order>;
  removeFirst: Verb<Change>;
  renumberFirst: Verb<Renumber>;
}

const _reference = exportReference("orders", "number", ["number", "title"]);

const file = handler<Order, State>((event, { orders }) => {
  require(orders.filter((row) => row.number === event.number).length === 0);
  orders.putKey(requestId(), { number: event.number, title: event.title });
});

const check = handler<Order, State>((event, { orders }) => {
  const found = orders.find((row) => row.number === event.number);
  require(found !== undefined);
  require(found.title === event.title);
});

const removeFirst = handler<Change, State>((event, { orders }) => {
  const initial = orders.find((row) => row.number === event.number);
  require(initial !== undefined);
  require(initial.title === event.priorTitle);
  orders.deleteKey(event.id);
  const after = orders.find((row) => row.number === event.number);
  require(after !== undefined);
  require(after.title === event.nextTitle);
});

const renumberFirst = handler<Renumber, State>((event, { orders }) => {
  const initial = orders.find((row) => row.number === event.number);
  require(initial !== undefined);
  require(initial.title === event.priorTitle);
  require(orders.filter((row) => row.number === event.nextNumber).length === 0);
  require(orders.hasKey(event.id));
  orders.putKey(event.id, {
    number: event.nextNumber,
    title: event.priorTitle,
  });
  require(initial.number === event.nextNumber);
  const staged = orders.find((row) => row.number === event.nextNumber);
  require(staged !== undefined);
  require(staged.title === event.priorTitle);
  const after = orders.find((row) => row.number === event.number);
  require(after !== undefined);
  require(after.title === event.nextTitle);
});

export default pattern<State, Output>(({ orders }) => ({
  orders: orders.toSorted(compareRowKeys).slice(0, 20).map((row) => ({
    $key: rowKey(row),
    number: row.number,
    title: row.title,
  })),
  file: file({ orders }),
  check: check({ orders }),
  removeFirst: removeFirst({ orders }),
  renumberFirst: renumberFirst({ orders }),
}));
