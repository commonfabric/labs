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

interface Bin {
  aisle: string;
  held: Integer;
}
interface Warehouse {
  bins: PerSpace<LocalRelation<Bin, "writer">>;
}
interface PutBin extends Bin {
  key: string;
}
interface Reset {
  aisle: string;
}
interface View {
  bins: Bin[];
  putBin: Verb<PutBin>;
  clearHolds: Verb<Reset>;
}
const putBin = handler<PutBin, Warehouse>((event, { bins }) => {
  bins.putKey(event.key, { aisle: event.aisle, held: event.held });
});
const clearHolds = handler<Reset, Warehouse>((event, { bins }) => {
  for (const bin of bins.toSorted(compareRowKeys)) {
    if (bin.aisle === event.aisle) {
      const held = bin.held;
      require(held >= 0);
      bins.putKey(rowKey(bin), { aisle: bin.aisle, held: 0 });
    }
  }
});

export default pattern<Warehouse, View>(({ bins }) => ({
  bins: bins.toSorted(compareRowKeys).map((bin) => ({
    aisle: bin.aisle,
    held: bin.held,
  })),
  putBin: putBin({ bins }),
  clearHolds: clearHolds({ bins }),
}));
