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
interface RecordRow {
  status: string;
}
interface Store {
  stock: PerSpace<LocalRelation<Stock, "writer">>;
  filings: PerSpace<LocalRelation<RecordRow, "writer">>;
}
interface Receipt {
  id: string;
  sku: string;
  units: Integer;
  tentative: boolean;
}
interface Out {
  stock: { key: string; units: Integer }[];
  filings: { key: string; status: string }[];
  open: Verb<{ sku: string; units: Integer }>;
  receive: Verb<Receipt>;
}

const open = handler<{ sku: string; units: Integer }, Pick<Store, "stock">>(
  (event, { stock }) => {
    stock.putKey(event.sku, { units: event.units });
  },
);

const receive = handler<Receipt, Store>((event, { stock, filings }) => {
  filings.putKey(event.id, { status: "received" });
  if (event.tentative) return;
  const previous = stock.field(event.sku, "units");
  if (previous === null) {
    return;
  }
  require(event.units > 0);
  stock.putKey(event.sku, { units: previous + event.units });
  require(filings.field(event.id, "status") === "received");
  // deno-lint-ignore no-unused-labels -- The row compiler locks this write under the label.
  posted: filings.putKey(event.id, { status: "posted" });
});

export default pattern<Store, Out>(({ stock, filings }) => ({
  stock: stock.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    units: row.units,
  })),
  filings: filings.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    status: row.status,
  })),
  open: open({ stock }),
  receive: receive({ stock, filings }),
}));
