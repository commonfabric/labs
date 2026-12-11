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
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Line {
  units: Integer;
  unitCents: Integer;
  discountCents: Integer;
}
interface Inventory {
  lines: PerSpace<LocalRelation<Line, "writer">>;
}
interface Quote extends Line {
  sku: string;
}
interface View {
  prices: { sku: string; netCents: Integer; remainderCents: Integer }[];
  quote: Verb<Quote>;
}
const quote = handler<Quote, Inventory>((event, { lines }) => {
  lines.putKey(event.sku, {
    units: event.units,
    unitCents: event.unitCents,
    discountCents: event.discountCents,
  });
});

export default pattern<Inventory, View>(({ lines }) => ({
  prices: lines.toSorted(compareRowKeys).map((row) => ({
    sku: rowKey(row),
    netCents: row.units * row.unitCents + -row.discountCents,
    remainderCents: (row.units * row.unitCents - row.discountCents) % 100,
  })),
  quote: quote({ lines }),
}));
