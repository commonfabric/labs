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
} from "@commonfabric/pattern-language/prototype";

interface Stock {
  units: Integer;
}
interface Change {
  before: Integer;
  after: Integer;
}
type Shelves = LocalRelation<Stock, "writer">;
type Ledger = LocalRelation<Change, "writer">;

interface Warehouse {
  stock: PerSpace<LocalRelation<Stock, "writer">>;
  history: PerSpace<LocalRelation<Change, "writer">>;
}
interface Seed {
  key: string;
  units: Integer;
}
interface ChangeUnits extends Seed {
  movement: string;
}
interface View {
  movements: { id: string; before: Integer; after: Integer }[];
  seed: Verb<Seed>;
  restock: Verb<ChangeUnits>;
  ship: Verb<ChangeUnits>;
}

function checkBin(bins: Shelves, key: string): void {
  require(bins.hasKey(key));
}

const recordAdjustment = (
  bins: Shelves,
  ledger: Ledger,
  key: string,
  movement: string,
  before: Integer,
  after: Integer,
): void => {
  checkBin(bins, key);
  require(after >= 0);
  bins.putKey(key, { units: after });
  ledger.putKey(movement, { before, after });
};

const seed = handler<Seed, Pick<Warehouse, "stock">>((event, { stock }) => {
  stock.putKey(event.key, { units: event.units });
});

const restock = handler<ChangeUnits, Warehouse>((event, { stock, history }) => {
  recordAdjustment(
    stock,
    history,
    event.key,
    event.movement,
    stock.field(event.key, "units")!,
    event.units,
  );
});

const ship = handler<ChangeUnits, Warehouse>((event, { stock, history }) => {
  const before = stock.field(event.key, "units");
  require(before !== null);
  recordAdjustment(
    stock,
    history,
    event.key,
    event.movement,
    before,
    before - event.units,
  );
});

export default pattern<Warehouse, View>(({ stock, history }) => ({
  movements: history.toSorted(compareRowKeys).map((row) => ({
    id: rowKey(row),
    before: row.before,
    after: row.after,
  })),
  seed: seed({ stock }),
  restock: restock({ stock, history }),
  ship: ship({ stock, history }),
}));
