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
  compositeKey,
  type Integer,
  type LocalRelation,
  publicItemEditedWindow,
  publicItemRoute,
  publicRecordLookup,
  requestId,
  require,
  rowKey,
  seedRows,
  selectedItemRows,
  selectedItemState,
  selectedItemValue,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Machine {
  title: string;
}

interface Entry extends Statement {
  machine: string;
  logged: Integer;
  note: string;
}

interface Correction extends Statement {
  entry: string;
  machine: string;
  removed: boolean;
  replacement: string;
  amended: Integer;
}

interface State {
  machines: PerSpace<LocalRelation<Machine, "writer">>;
  entries: PerSpace<LocalRelation<Entry, "issuer">>;
  corrections: PerSpace<LocalRelation<Correction, "issuer">>;
}

type Log = { machine: string; note: string; logged: Integer };
type Correct = {
  entry: string;
  machine: string;
  removed: boolean;
  replacement: string;
  amended: Integer;
};

interface Visible {
  machines: { $key: string; title: string }[];
}

interface Verbs {
  log: Verb<Log>;
  correct: Verb<Correct>;
}

type View = Visible & Verbs & { [UI]: unknown };

const log = handler<Log, Pick<State, "machines" | "entries">>(
  (event, { machines, entries }, { issuer }) => {
    require(machines.hasKey(event.machine));
    entries.putKey(compositeKey(issuer, requestId()), {
      machine: event.machine,
      logged: event.logged,
      note: event.note,
    });
  },
);

const correct = handler<Correct, Pick<State, "corrections">>(
  (event, { corrections }, { issuer }) => {
    // The declared native binding independently checks that the target and
    // parent belong to this issuer before any correction reaches the store.
    corrections.putKey(compositeKey(issuer, event.entry), {
      entry: event.entry,
      machine: event.machine,
      removed: event.removed,
      replacement: event.replacement,
      amended: event.amended,
    });
  },
);

export const initial = seedRows({
  machines: {
    bench: { title: "Turner's bench" },
    press: { title: "Shop press" },
  },
});
export const itemRoute = publicItemRoute("key");
export const item = publicRecordLookup("machines", ["title"]);
export const history = publicItemEditedWindow({
  entries: {
    relation: "entries",
    parent: "machine",
    order: "logged",
    text: "note",
  },
  changes: {
    relation: "corrections",
    target: "entry",
    parent: "machine",
    retired: "removed",
    text: "replacement",
    edited: "amended",
  },
  output: "journal",
  collection: "entries",
});

export default pattern<State, View>(({ machines, entries, corrections }) => ({
  machines: machines.toSorted(compareRowKeys).slice(0, 2).map((row) => ({
    $key: rowKey(row),
    title: row.title,
  })),
  log: log({ machines, entries }),
  correct: correct({ corrections }),
  [UI]: template((view: Visible, _verbs: Verbs) => (
    <div>
      {selectedItemState("active")
        ? (
          <section data-item-detail="" aria-label="Maintenance journal">
            <a href="#" data-item-board="">Back to machines</a>
            <h2>{selectedItemValue("title", "text")}</h2>
            {selectedItemRows(
              [{
                projection: "journal",
                collection: "entries",
                key: "id",
                fields: {
                  note: ["body", "text"],
                  changed: ["editedAt", "dateTime"],
                },
              }],
              2,
              "No entries.",
            ).map((row) => (
              <article key={row.$key}>
                <p>{row.note}</p>
                {row.changed && <p>Edited</p>}
              </article>
            ))}
          </section>
        )
        : (
          <section data-item-list="" aria-label="Machines">
            {view.machines.map((machine) => (
              <article key={machine.$key}>
                <a href="#" data-item-key={machine.$key}>{machine.title}</a>
              </article>
            ))}
          </section>
        )}
    </div>
  )),
}));
