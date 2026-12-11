import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  mixedIssuerStorage,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Preference extends Statement {
  project: string;
  weight: Integer;
}

interface State {
  priorities: PerSpace<LocalRelation<Preference, "issuer">>;
}

type Rank = { key: string; project: string; weight: Integer };

interface View {
  priorities: (Pick<Preference, "project" | "weight"> & { $key: string })[];
  rank: Verb<Rank>;
}

export const preferenceStorage = mixedIssuerStorage("priorities", {
  issuer: "voter",
  project: "project_name",
  weight: "points",
});

const rank = handler<Rank, State>((event, { priorities }) => {
  priorities.putKey(event.key, {
    project: event.project,
    weight: event.weight,
  });
});

export default pattern<State, View>(({ priorities }) => ({
  priorities: priorities.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    project: row.project,
    weight: row.weight,
  })),
  rank: rank({ priorities }),
}));
