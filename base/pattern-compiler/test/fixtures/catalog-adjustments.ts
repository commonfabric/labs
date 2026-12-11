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
  memo: string;
}
interface Catalogue {
  stock: PerSpace<LocalRelation<Stock, "writer">>;
}
interface Initial extends Stock {
  sku: string;
}
interface Adjustment {
  sku: string;
  delta: Integer;
  memo?: string;
}
interface Batch {
  changes: readonly Adjustment[];
}
interface Apply {
  batch: Batch;
}
interface View {
  stock: { sku: string; units: Integer; memo: string }[];
  file: Verb<Initial>;
  apply: Verb<Apply>;
}

const file = handler<Initial, Catalogue>((event, { stock }) => {
  stock.putKey(event.sku, { units: event.units, memo: event.memo });
});

const apply = handler<Apply, Catalogue>(({ batch: { changes } }, { stock }) => {
  for (const { sku: key, delta, memo: replacement } of changes) {
    const previous = stock.field(key, "units");
    const memo = stock.field(key, "memo");
    require(previous !== null);
    require(memo !== null);
    const units = previous + delta;
    require(units >= 0);
    stock.putKey(key, { units, memo: replacement ?? memo });
  }
});

export default pattern<Catalogue, View>(({ stock }) => ({
  stock: stock.toSorted(compareRowKeys).map((row) => ({
    sku: rowKey(row),
    units: row.units,
    memo: row.memo,
  })),
  file: file({ stock }),
  apply: apply({ stock }),
}));
