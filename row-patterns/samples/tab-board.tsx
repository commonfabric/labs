import {
  type Default,
  handler,
  pattern,
  type PerSession,
  type PerSpace,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface RecordFields {
  group: string;
  title: string;
}

interface State {
  records: PerSpace<LocalRelation<RecordFields, "writer">>;
  chosen: PerSession<Writable<Default<string, "North">>>;
}

interface Screen {
  group: string;
  cards: { $key: string; title: string }[];
}

interface Actions {
  file: Verb<RecordFields>;
  openGroup: Verb<{ group: string }>;
}

const file = handler<RecordFields, Pick<State, "records">>(
  (event, { records }) => {
    const title = event.title.trim();
    require(title !== "");
    require(records.length < 12);
    records.putKey(requestId(), { group: event.group, title });
  },
);

const openGroup = handler<{ group: string }, Pick<State, "chosen">>(
  (event, { chosen }) => {
    chosen.set(event.group);
  },
);

export default pattern<State, Screen & Actions & { [UI]: unknown }>(
  ({ records, chosen }) => {
    const group = chosen.get();
    return {
      group,
      cards: records
        .filter((row) => row.group === group)
        .toSorted(compareRowKeys)
        .map((row) => ({ $key: rowKey(row), title: row.title }))
        .slice(0, 12),
      file: file({ records }),
      openGroup: openGroup({ chosen }),
      [UI]: template((view: Screen, verbs: Actions) => (
        <section aria-label="Tab board">
          <h2>Tab board</h2>
          <p>Showing {view.group}</p>
          <button
            type="button"
            onClick={() => verbs.openGroup({ group: "North" })}
          >
            Show North
          </button>
          <button
            type="button"
            onClick={() => verbs.openGroup({ group: "South" })}
          >
            Show South
          </button>
          <form onSubmit={submit(verbs.file)}>
            <label>
              Record title<input
                name="title"
                aria-label="Record title"
                type="text"
              />
            </label>
            <label>
              Group<input name="group" aria-label="Group" type="text" />
            </label>
            <button type="submit">File record</button>
          </form>
          <ol>
            {view.cards.map((row) => <li key={row.$key}>{row.title}</li>)}
          </ol>
        </section>
      )),
    };
  },
);
