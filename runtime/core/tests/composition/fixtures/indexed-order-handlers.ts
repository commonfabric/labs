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

interface NumberInput {
  number: Integer;
}

interface Move extends Order {
  id: string;
  priorNumber: Integer;
}

interface State {
  orders: PerSpace<LocalRelation<Order, "writer">>;
}

interface Output {
  orders: (Order & { $key: string })[];
  file: Verb<Order>;
  check: Verb<NumberInput>;
  move: Verb<Move>;
}

const _reference = exportReference("orders", "number", ["number", "title"]);

const file = handler<Order, State>((event, { orders }) => {
  require(orders.filter((row) => row.number === event.number).length === 0);
  orders.putKey(requestId(), { number: event.number, title: event.title });
});

const check = handler<NumberInput, State>((event, { orders }) => {
  require(orders.filter((row) => row.number === event.number).length === 1);
});

const move = handler<Move, State>((event, { orders }) => {
  require(
    orders.filter((row) => row.number === event.priorNumber).length === 1,
  );
  require(orders.filter((row) => row.number === event.number).length === 0);
  require(orders.hasKey(event.id));
  orders.putKey(event.id, { number: event.number, title: event.title });
  require(
    orders.filter((row) => row.number === event.priorNumber).length === 0,
  );
  require(orders.filter((row) => row.number === event.number).length === 1);
});

export default pattern<State, Output>(({ orders }) => ({
  orders: orders.toSorted(compareRowKeys).slice(0, 20).map((row) => ({
    $key: rowKey(row),
    number: row.number,
    title: row.title,
  })),
  file: file({ orders }),
  check: check({ orders }),
  move: move({ orders }),
}));
