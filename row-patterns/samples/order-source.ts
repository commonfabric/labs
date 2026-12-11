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

interface Identity {
  id: string;
}

interface State {
  orders: PerSpace<LocalRelation<Order, "writer">>;
}

interface Output {
  orders: (Order & { $key: string })[];
  file: Verb<Order>;
  renumber: Verb<Identity & Order>;
  remove: Verb<Identity>;
}

const _reference = exportReference("orders", "number", ["number", "title"]);

const file = handler<Order, State>((event, { orders }) => {
  require(orders.filter((order) => order.number === event.number).length === 0);
  orders.putKey(requestId(), { number: event.number, title: event.title });
});

const renumber = handler<Identity & Order, State>((event, { orders }) => {
  require(orders.filter((order) => order.number === event.number).length === 0);
  require(orders.hasKey(event.id));
  orders.putKey(event.id, { number: event.number, title: event.title });
});

const remove = handler<Identity, State>((event, { orders }) => {
  require(orders.hasKey(event.id));
  orders.deleteKey(event.id);
});

export default pattern<State, Output>(({ orders }) => ({
  orders: orders.toSorted(compareRowKeys).slice(0, 20).map((row) => ({
    $key: rowKey(row),
    number: row.number,
    title: row.title,
  })),
  file: file({ orders }),
  renumber: renumber({ orders }),
  remove: remove({ orders }),
}));
