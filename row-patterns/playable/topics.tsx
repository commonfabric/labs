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
  compareText,
  compositeKey,
  type Integer,
  type LocalRelation,
  require,
  rowKey,
  seedRows,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface NumberSlot {
  number: Integer;
}

interface Topic extends Statement {
  number: Integer;
  title: string;
  body: string;
}

interface Reference extends Statement {
  sourceId: string;
  targetId: string;
}

interface Board {
  numbers: PerSpace<LocalRelation<NumberSlot, "writer">>;
  topics: PerSpace<LocalRelation<Topic, "issuer">>;
  references: PerSpace<LocalRelation<Reference, "issuer">>;
}

interface FileTopic {
  title: string;
  body: string;
}

interface AddReference {
  sourceId: string;
  targetId: string;
}

interface Visible {
  topics: { $key: string; number: Integer; title: string; body: string }[];
  references: { sourceId: string; targetId: string }[];
}

interface Verbs {
  file: Verb<FileTopic>;
  addReference: Verb<AddReference>;
}

interface TopicLink {
  $key: string;
  label: string;
}
interface TopicView {
  $key: string;
  title: string;
  body: string;
  references: TopicLink[];
  choices: TopicLink[];
  hasReferences: boolean;
  canReference: boolean;
}
interface BoardView {
  searching: boolean;
  searchNotice: string;
  topicNotice: string;
  emptyNotice: string;
  hasTopics: boolean;
  rows: (TopicLink & { selected: boolean })[];
  detail: TopicView[];
}
type BoardActions = Verbs & {
  searchTopics: Verb<{ query: string }>;
  clearTopicSearch: Verb<Record<string, never>>;
  openTopic: Verb<{ row: string }>;
};

type Output = Visible & Verbs & { [UI]: unknown };
export const initial = seedRows({ numbers: { last: { number: 0 } } });

const fileTopic = handler<FileTopic, Pick<Board, "numbers" | "topics">>(
  (event, { numbers, topics }) => {
    const title = event.title.trim();
    require(title !== "");
    const number = numbers.field("last", "number")! + 1;
    topics.putKey(compositeKey(number), {
      number: number,
      title: title,
      body: event.body,
    });
    numbers.putKey("last", { number: number });
  },
);

const linkTopic = handler<AddReference, Pick<Board, "topics" | "references">>(
  (event, { topics, references }, { issuer }) => {
    require(topics.field(event.sourceId, "issuer") === issuer);
    require(topics.hasKey(event.targetId));
    require(event.sourceId !== event.targetId);
    const key = compositeKey(event.sourceId, event.targetId);
    references.putKey(key, {
      sourceId: event.sourceId,
      targetId: event.targetId,
    }, references.hasKey(key) === false);
  },
);

export default pattern<Board, Output>(({ numbers, topics, references }) => ({
  topics: topics.toSorted((a, b) =>
    (b.number - a.number) || compareRowKeys(a, b)
  ).slice(0, 50)
    .map((row) => ({
      $key: rowKey(row),
      number: row.number,
      title: row.title,
      body: row.body,
    })),
  references: references.toSorted((a, b) =>
    compareText(a.sourceId, b.sourceId) ||
    compareText(a.targetId, b.targetId) ||
    compareRowKeys(a, b)
  ).map((row) => ({ sourceId: row.sourceId, targetId: row.targetId })),
  file: fileTopic({ numbers, topics }),
  addReference: linkTopic({ topics, references }),
  [UI]: template(
    "topics",
    (view: BoardView, verbs: BoardActions) => (
      <div className="columns topics">
        <section className="panel">
          <h2>Board</h2>
          <form className="form" onSubmit={submit(verbs.searchTopics)}>
            <label className="field">
              Search topics<input name="query" maxLength={500} required />
            </label>
            <button type="submit" className="primary">Search</button>
          </form>
          <p className="meta" role="status">{view.searchNotice}</p>
          {view.searching && (
            <button
              type="button"
              className="text-button"
              onClick={() => verbs.clearTopicSearch({})}
            >
              Clear search
            </button>
          )}
          {view.hasTopics
            ? (
              <div>
                {view.rows.map((topic) => (
                  <button
                    key={topic.$key}
                    type="button"
                    className="topic-link"
                    aria-pressed={topic.selected}
                    onClick={() => verbs.openTopic({ row: topic.$key })}
                  >
                    {topic.label}
                  </button>
                ))}
              </div>
            )
            : <p className="empty">{view.emptyNotice}</p>}
        </section>
        <div className="stack">
          <p className="meta" role="status">{view.topicNotice}</p>
          {view.detail.map((topic) => (
            <section key={topic.$key} className="panel">
              <h2>{topic.title}</h2>
              <p className="message-text">{topic.body}</p>
              <h3>References</h3>
              {topic.hasReferences
                ? (
                  <div>
                    {topic.references.map((reference) => (
                      <button
                        key={reference.$key}
                        type="button"
                        className="text-button"
                        onClick={() => verbs.openTopic({ row: reference.$key })}
                      >
                        {reference.label}
                      </button>
                    ))}
                  </div>
                )
                : <p className="empty">No related topics yet.</p>}
              {topic.canReference && (
                <form
                  className="form"
                  onSubmit={submit(verbs.addReference, {
                    sourceId: topic.$key,
                  })}
                >
                  <label className="field">
                    Related topic<select name="targetId">
                      {topic.choices.map((choice) => (
                        <option key={choice.$key} value={choice.$key}>
                          {choice.label}
                        </option>
                      ))}
                    </select>
                  </label>
                  <button type="submit" className="primary">
                    Add reference
                  </button>
                </form>
              )}
            </section>
          ))}
          <section className="panel" data-writer-only="">
            <h2>File a topic</h2>
            <form className="form" onSubmit={submit(verbs.file)}>
              <label className="field">
                Title<input name="title" maxLength={120} required />
              </label>
              <label className="field">
                Description<textarea name="body" maxLength={4000} required />
              </label>
              <button type="submit" className="primary">File topic</button>
            </form>
          </section>
        </div>
      </div>
    ),
  ),
}));
