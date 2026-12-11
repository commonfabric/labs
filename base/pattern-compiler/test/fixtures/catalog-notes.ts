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
  memo: string;
  limit: Integer;
  checked: boolean;
}
interface Catalogue {
  stock: PerSpace<LocalRelation<Stock, "writer">>;
}
interface Initial extends Stock {
  sku: string;
}
interface Note {
  sku: string;
  memo?: string | null;
  limit?: Integer | null;
  checked?: boolean | null;
}
interface Apply {
  batch: { notes: readonly Note[] };
}
interface View {
  stock: (Stock & { sku: string })[];
  file: Verb<Initial>;
  annotate: Verb<Apply>;
}

const file = handler<Initial, Catalogue>((event, { stock }) => {
  stock.putKey(event.sku, {
    memo: event.memo,
    limit: event.limit,
    checked: event.checked,
  });
});

const annotate = handler<Apply, Catalogue>((event, { stock }) => {
  for (const note of event.batch.notes) {
    const memo = stock.field(note.sku, "memo");
    const limit = stock.field(note.sku, "limit");
    const checked = stock.field(note.sku, "checked");
    require(memo !== null);
    require(limit !== null);
    require(checked !== null);
    stock.putKey(note.sku, {
      memo: note.memo === undefined
        ? memo
        : null === note.memo
        ? "Auto"
        : note.memo,
      limit: note.limit ?? limit,
      checked: undefined !== note.checked ? note.checked ?? false : checked,
    });
  }
});

export default pattern<Catalogue, View>(({ stock }) => ({
  stock: stock.toSorted(compareRowKeys).map((row) => ({
    sku: rowKey(row),
    memo: row.memo,
    limit: row.limit,
    checked: row.checked,
  })),
  file: file({ stock }),
  annotate: annotate({ stock }),
}));
