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

interface Label {
  text: string;
  cut: string;
  marker: string;
  before: Integer;
}

interface Labels {
  entries: PerSpace<LocalRelation<Label, "writer">>;
}

interface Edit {
  key: string;
  text: string;
  marker: string;
  start: Integer;
  end: Integer;
}

interface Visible {
  entries: {
    $key: string;
    cut: string;
    full: string;
    prefix: string;
    last: Integer;
    before: Integer;
  }[];
  update: Verb<Edit>;
}

const update = handler<Edit, Labels>((event, { entries }) => {
  entries.putKey(event.key, {
    text: event.text.trim(),
    cut: event.text.slice(event.start, event.end),
    marker: event.marker,
    before: event.text.lastIndexOf(event.marker, event.start),
  });
});

export default pattern<Labels, Visible>(({ entries }) => ({
  entries: entries.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    cut: row.cut,
    full: row.text.slice(undefined),
    prefix: row.text.lastIndexOf(row.marker, undefined) < 0
      ? ""
      : row.text.substring(row.text.lastIndexOf(row.marker), 0),
    last: row.text.lastIndexOf(row.marker),
    before: row.before,
  })),
  update: update({ entries }),
}));
