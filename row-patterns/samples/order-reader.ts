import { pattern, type PerSpace } from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  inputReference,
  type Integer,
  type LocalRelation,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Order {
  title: string;
  number: Integer;
}

interface State {
  order: PerSpace<LocalRelation<Order, "owner">>;
}

interface Output {
  order: (Order & { $key: string })[];
}

const _reference = inputReference("order", "number");

export default pattern<State, Output>(({ order }) => ({
  order: order.toSorted(compareRowKeys).slice(0, 1).map((row) => ({
    $key: rowKey(row),
    title: row.title,
    number: row.number,
  })),
}));
