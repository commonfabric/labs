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

type Change =
  | { kind: "recount"; sku: string; units: Integer }
  | { kind: "label"; sku: string; memo: string };

interface Apply {
  change: Change;
}

interface View {
  stock: (Stock & { sku: string })[];
  file: Verb<Initial>;
  apply: Verb<Apply>;
}

const file = handler<Initial, Catalogue>((event, { stock }) => {
  stock.putKey(event.sku, { units: event.units, memo: event.memo });
});

const apply = handler<Apply, Catalogue>((event, { stock }) => {
  switch (event.change.kind) {
    case "recount":
      {
        require(event.change.units >= 0);
        const memo = stock.field(event.change.sku, "memo");
        require(memo !== null);
        stock.putKey(event.change.sku, { units: event.change.units, memo });
      }
      break;
    case "label":
      {
        const units = stock.field(event.change.sku, "units");
        require(units !== null);
        stock.putKey(event.change.sku, { units, memo: event.change.memo });
      }
      break;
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
