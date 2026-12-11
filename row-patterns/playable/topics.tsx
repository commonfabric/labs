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
interface TopicCard extends TopicLink {
  selected: boolean;
  badge: string;
  cardTitle: string;
  snippet: string;
  cardMeta: string;
}

interface ArchiveComment {
  $key: string;
  commentBody: string;
  commentAuthor: string;
  commentTime: string;
}

interface ArchiveLink {
  $key: string;
  linkLabel: string;
  kind: string;
  safeUrl?: string;
  hasWebUrl: boolean;
  linkByline: string;
}

interface TopicView {
  $key: string;
  title: string;
  body: string;
  heading: string;
  badge: string;
  byline: string;
  hasDiscussion: boolean;
  comments: ArchiveComment[];
  archiveLinks: ArchiveLink[];
  backlinks: TopicLink[];
  hasBacklinks: boolean;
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
  rows: TopicCard[];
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
      <div className="topics topics-editorial">
        <section className="topic-board" aria-label="Topic board">
          <div className="topic-board-header">
            <h2>Board</h2>
            <form className="form" onSubmit={submit(verbs.searchTopics)}>
              <label className="field">
                Search topics<input name="query" maxLength={500} required />
              </label>
              <button type="submit">Search</button>
            </form>
            {view.searchNotice &&
              <p className="meta" role="status">{view.searchNotice}</p>}
            {view.searching && (
              <button
                type="button"
                className="text-button"
                onClick={() => verbs.clearTopicSearch({})}
              >
                Clear search
              </button>
            )}
          </div>
          {view.hasTopics
            ? (
              <div className="topic-cards">
                {view.rows.map((topic) => (
                  <article key={topic.$key} className="topic-card">
                    <span className="topic-badge">{topic.badge}</span>
                    <div className="topic-card-copy">
                      <h3>{topic.cardTitle}</h3>
                      {topic.snippet && (
                        <p className="topic-snippet">{topic.snippet}</p>
                      )}
                      {topic.cardMeta && (
                        <p className="topic-caption">{topic.cardMeta}</p>
                      )}
                    </div>
                    <button
                      type="button"
                      className="topic-link"
                      aria-label={topic.label}
                      aria-pressed={topic.selected}
                      onClick={() =>
                        verbs.openTopic({ row: topic.$key })}
                    >
                      Open
                    </button>
                  </article>
                ))}
              </div>
            )
            : <p className="empty">{view.emptyNotice}</p>}
          <section className="topic-filing" data-writer-only="">
            <h3>File a topic</h3>
            <form className="form" onSubmit={submit(verbs.file)}>
              <label className="field">
                Title<input name="title" maxLength={120} required />
              </label>
              <label className="field">
                Description<textarea name="body" maxLength={4000} />
              </label>
              <button type="submit" className="primary">File topic</button>
            </form>
          </section>
        </section>
        <div className="topic-detail">
          {view.topicNotice && (
            <p className="meta" role="status">{view.topicNotice}</p>
          )}
          {view.detail.map((topic) => (
            <article key={topic.$key} className="topic-detail-item">
              <div className="topic-detail-header">
                <span className="topic-badge">{topic.badge}</span>
                <h2 aria-label={topic.title}>{topic.heading}</h2>
              </div>
              {topic.byline && (
                <p className="topic-caption topic-byline">{topic.byline}</p>
              )}
              <section className="topic-section">
                <h3>Body</h3>
                {topic.body
                  ? <p className="message-text">{topic.body}</p>
                  : <p className="empty">No body yet.</p>}
              </section>
              <section className="topic-section">
                <h3>Links</h3>
                {topic.archiveLinks.map((link) => (
                  <div key={link.$key} className="topic-detail-link">
                    {link.kind && (
                      <span className="topic-badge topic-link-badge">
                        {link.kind}
                      </span>
                    )}
                    {link.hasWebUrl
                      ? (
                        <a
                          href={link.safeUrl}
                          data-external-link=""
                          target="_blank"
                          rel="noopener noreferrer"
                        >
                          {link.linkLabel}
                        </a>
                      )
                      : <span>{link.linkLabel}</span>}
                    {link.linkByline && (
                      <span className="topic-caption">{link.linkByline}</span>
                    )}
                  </div>
                ))}
                {topic.hasReferences
                  ? (
                    <div className="topic-references">
                      {topic.references.map((reference) => (
                        <button
                          key={reference.$key}
                          type="button"
                          className="text-button"
                          onClick={() =>
                            verbs.openTopic({ row: reference.$key })}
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
              {topic.hasDiscussion && (
                <section className="topic-section">
                  <h3>Thread</h3>
                  {topic.comments.length
                    ? (
                      <div className="topic-comments">
                        {topic.comments.map((comment) => (
                          <article key={comment.$key} className="topic-comment">
                            <div className="topic-comment-meta">
                              {comment.commentAuthor && (
                                <span className="topic-comment-author">
                                  {comment.commentAuthor}
                                </span>
                              )}
                              {comment.commentTime && (
                                <span className="topic-caption">
                                  {comment.commentTime}
                                </span>
                              )}
                            </div>
                            <p className="message-text">
                              {comment.commentBody}
                            </p>
                          </article>
                        ))}
                      </div>
                    )
                    : <p className="empty">No comments yet.</p>}
                </section>
              )}
              {topic.hasBacklinks && (
                <section className="topic-section">
                  <h3>Referenced by</h3>
                  <div className="topic-references">
                    {topic.backlinks.map((backlink) => (
                      <button
                        key={backlink.$key}
                        type="button"
                        className="text-button"
                        onClick={() => verbs.openTopic({ row: backlink.$key })}
                      >
                        {backlink.label}
                      </button>
                    ))}
                  </div>
                </section>
              )}
            </article>
          ))}
        </div>
      </div>
    ),
  ),
}));
