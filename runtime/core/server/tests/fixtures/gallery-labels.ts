import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  publicTextIndex,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Label extends Statement {
  exhibit: string;
  caption: string;
}

interface State {
  labels: PerSpace<LocalRelation<Label, "issuer">>;
}

interface UpdateLabel {
  key: string;
  exhibit: string;
  caption: string;
}

interface View {
  labels: (Pick<Label, "exhibit" | "caption"> & { $key: string })[];
  label: Verb<UpdateLabel>;
}

export const exhibitLabels = publicTextIndex("labels", "exhibit");

const label = handler<UpdateLabel, State>((event, { labels }) => {
  labels.putKey(event.key, { exhibit: event.exhibit, caption: event.caption });
});

export default pattern<State, View>(({ labels }) => ({
  labels: labels.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    exhibit: row.exhibit,
    caption: row.caption,
  })),
  label: label({ labels }),
}));
