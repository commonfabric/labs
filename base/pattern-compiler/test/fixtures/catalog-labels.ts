import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compositeKey,
  type Integer,
  type LocalKey,
  type LocalRelation,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Label {
  text: string;
  marker: string;
  end: Integer;
  prefixed: boolean;
  marked: boolean;
}
interface State {
  labels: PerSpace<LocalRelation<Label, "writer">>;
}
interface PutLabel {
  sku: string;
  text: string;
  marker: string;
  end: Integer;
}
interface View {
  labels: {
    sku: string;
    units: number;
    markerKey: LocalKey;
    markerOffset: number;
    caption: string;
    hasMarker: boolean;
    suffixAtEnd: boolean;
    containsSeparator: boolean;
    prefixAtOne: boolean;
    prefixed: boolean;
    marked: boolean;
  }[];
  put: Verb<PutLabel>;
}

const put = handler<PutLabel, State>((event, { labels }) => {
  labels.putKey(event.sku, {
    text: event.text,
    marker: event.marker,
    end: event.end,
    prefixed: event.text.startsWith("SKU:"),
    marked: event.text.includes(event.marker),
  });
});

export default pattern<State, View>(({ labels }) => ({
  labels: labels.toSorted(compareRowKeys).map((row) => ({
    sku: rowKey(row),
    units: row.text.length,
    markerKey: compositeKey(row.marker, row.end),
    markerOffset: row.text.indexOf(row.marker),
    caption: `${row.text} · ${row.end} · ${row.marked}` + " / " + row.marker,
    hasMarker: row.text.includes(row.marker, 1),
    suffixAtEnd: row.text.endsWith(row.marker, row.end),
    containsSeparator: row.text.includes(":"),
    prefixAtOne: row.text.startsWith(row.marker, 1),
    prefixed: row.prefixed,
    marked: row.marked,
  })),
  put: put({ labels }),
}));
