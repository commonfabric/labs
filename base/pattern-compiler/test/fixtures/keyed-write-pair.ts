import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Row {
  text: string;
}
interface State {
  rows: PerSpace<LocalRelation<Row, "writer">>;
}
interface Event {
  leftKey: string;
  rightKey: string;
  text: string;
}
interface View {
  entries: { key: string; text: string }[];
  record: Verb<Event>;
}

const record = handler<Event, State>((event, { rows }) => {
  rows.putKey(event.leftKey, { text: event.text });
  rows.putKey(event.rightKey, { text: event.text });
});
export default pattern<State, View>(({ rows }) => ({
  entries: rows.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    text: row.text,
  })),
  record: record({ rows }),
}));
