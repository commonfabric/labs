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

interface Label {
  text: string;
  position: Integer;
  unit: Integer;
}
interface Labels {
  entries: PerSpace<LocalRelation<Label, "writer">>;
}
interface Edit {
  key: string;
  label: string;
  position: Integer;
}
interface Visible {
  entries: {
    key: string;
    first: string;
    shortEnd: string;
    after: string;
    point: Integer;
    unit: Integer;
    fallback: Integer;
    pastEnd: boolean;
  }[];
  mark: Verb<Edit>;
}

const mark = handler<Edit, Labels>((event, { entries }) => {
  const label = event.label.trimStart();
  require(Number.isNaN(label.charCodeAt(event.position)) === false);
  entries.putKey(event.key, {
    text: label,
    position: event.position,
    unit: label.charCodeAt(event.position),
  });
});

export default pattern<Labels, Visible>(({ entries }) => ({
  entries: entries.toSorted(compareRowKeys).map((row) => ({
    key: rowKey(row),
    first: row.text.charAt(0),
    shortEnd: row.text.trimEnd(),
    after: row.text.charAt(row.text.length),
    point: row.text.codePointAt(row.position) ?? -1,
    unit: row.unit,
    fallback: row.text.codePointAt(row.text.length) ?? row.unit,
    pastEnd: Number.isNaN(row.text.charCodeAt(row.text.length)),
  })),
  mark: mark({ entries }),
}));
