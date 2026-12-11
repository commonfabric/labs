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
} from "@commonfabric/pattern-language/prototype";

interface LedgerRow {
  credit: Integer;
  debit: Integer;
}

interface Mark {
  set: boolean;
}

interface State {
  ledger: PerSpace<LocalRelation<LedgerRow, "writer">>;
  marks: PerSpace<LocalRelation<Mark, "writer">>;
}

interface Output {
  marked: boolean | null;
  seed: Verb<LedgerRow>;
  burn: Verb<Mark>;
}

const seed = handler<LedgerRow, Pick<State, "ledger">>((event, { ledger }) => {
  ledger.putKey("seed0000", { credit: event.credit, debit: event.debit });
});

const burn = handler<Mark, State>((event, { ledger, marks }) => {
  marks.putKey("mark", { set: event.set });
  const credits = ledger.toSorted(compareRowKeys).map((row) => row.credit)
    .reduce((total, value) => total + value, 0);
  const debits = ledger.toSorted(compareRowKeys).map((row) => row.debit)
    .reduce((total, value) => total + value, 0);
  require(credits !== 0);
  require(debits !== 0);
});

export default pattern<State, Output>(({ ledger, marks }) => ({
  marked: marks.field("mark", "set"),
  seed: seed({ ledger }),
  burn: burn({ ledger, marks }),
}));
