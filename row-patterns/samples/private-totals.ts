import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalRelation,
} from "@commonfabric/pattern-language/prototype";

interface Score extends Statement {
  value: Integer;
}

interface State {
  scores: PerSpace<LocalRelation<Score, "issuer", "issuer">>;
}

interface SetScore {
  key: string;
  value: Integer;
}

interface View {
  total: number;
  set: Verb<SetScore>;
}

const set = handler<SetScore, State>((event, { scores }, { issuer }) => {
  scores.putKey(compositeKey(issuer, event.key), { value: event.value });
});

export default pattern<State, View>(({ scores }) => ({
  total: scores.toSorted(compareRowKeys).map((row) => row.value)
    .reduce((total, value) => total + value, 0),
  set: set({ scores }),
}));
