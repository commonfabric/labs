import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  require,
  rowKey,
  seedRows,
} from "@commonfabric/pattern-language/prototype";

interface Stock {
  units: Integer;
}
interface Change {
  before: Integer;
  after: Integer;
}
interface Warehouse {
  stock: PerSpace<LocalRelation<Stock, "writer">>;
  history: PerSpace<LocalRelation<Change, "writer">>;
}
interface Restock {
  movement: string;
  units: Integer;
}
interface View {
  movement: { id: string; before: Integer; after: Integer }[];
  restock: Verb<Restock>;
}

export const initial = seedRows({ stock: { notebook: { units: 4 } } });

const restock = handler<Restock, Warehouse>((event, { stock, history }) => {
  const before = stock.field("notebook", "units")!;
  stock.putKey("notebook", { units: event.units });
  const after = stock.field("notebook", "units")!;
  require(after >= 0);
  history.putKey(event.movement, { before, after });
});

export default pattern<Warehouse, View>(({ stock, history }) => ({
  movement: history.toSorted(compareRowKeys).map((row) => ({
    id: rowKey(row),
    before: row.before,
    after: row.after,
  })),
  restock: restock({ stock, history }),
}));
