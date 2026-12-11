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

interface Witness {
  day: Integer;
  millis: Integer;
}

interface State {
  witnesses: PerSpace<LocalRelation<Witness, "writer">>;
}

interface Sample {
  day: Integer;
  millis: Integer;
}

interface View {
  day: Integer;
  witnesses: (Witness & { $key: string })[];
  sample: Verb<Sample>;
}

const sample = handler<Sample, State>((
  _event,
  { witnesses },
  { issuer, utcDay, time },
) => {
  witnesses.putKey(issuer, { day: utcDay, millis: time });
});

export default pattern<State, View>(({ witnesses }, { utcDay }) => ({
  day: utcDay,
  witnesses: witnesses.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    day: row.day,
    millis: row.millis,
  })),
  sample: sample({ witnesses }),
}));
