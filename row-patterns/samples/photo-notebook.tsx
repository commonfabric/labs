import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  type LocalRowLink,
  rowKey,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Specimen extends Statement {
  label: string;
  parent: LocalRowLink;
  ordinal: Integer;
}

interface Notebook {
  specimens: PerSpace<LocalRelation<Specimen, "issuer">>;
}

interface RecordSpecimen {
  label: string;
}

interface View {
  entries: { $key: string; label: string; issuer: Specimen["issuer"] }[];
  [UI]: unknown;
  record: Verb<RecordSpecimen>;
  recordPhotographed: Verb<RecordSpecimen>;
}

const record = handler<RecordSpecimen, Notebook>((event, { specimens }) => {
  specimens.push({
    label: event.label,
    parent: "",
    ordinal: specimens.reduce((max, row) =>
      Math.max(max, row.ordinal), specimens[0]?.ordinal ?? 0) + 1,
  });
});

const recordPhotographed = handler<RecordSpecimen, Notebook>(
  (event, { specimens }) => {
    specimens.push({
      label: event.label,
      parent: "",
      ordinal: specimens.reduce((max, row) =>
        Math.max(max, row.ordinal), specimens[0]?.ordinal ?? 0) + 1,
    });
  },
);

export default pattern<Notebook, View>(({ specimens }) => ({
  entries: specimens.toSorted((a, b) =>
    (a.ordinal - b.ordinal) || compareRowKeys(a, b)
  ).map((row) => ({
    $key: rowKey(row),
    label: row.label,
    issuer: row.issuer,
  })),
  record: record({ specimens }),
  recordPhotographed: recordPhotographed({ specimens }),
  [UI]: template((
    view: Pick<View, "entries">,
    _verbs: Pick<View, "record">,
  ) => (
    <section aria-label="Field notebook">
      <h2>Field notebook</h2>
      <details data-row-file-directory="">
        <summary>Photograph archive</summary>
        <div data-row-file-list="" />
      </details>
      {view.entries.map((entry) => (
        <article key={entry.$key}>
          <h3>{entry.label}</h3>
          <div data-row-files={entry.$key} data-row-file-upload="true" />
        </article>
      ))}
    </section>
  )),
}));
