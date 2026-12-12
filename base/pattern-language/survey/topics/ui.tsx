// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A numbered discussion board with shared activity and session-local drafts. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AuthoredByCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  searchText,
  UI,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface Audit {
  by: { kind: "agent"; name: string; principal: Principal };
  at: number;
}

type AuthoredAudit<Writer> = AuthoredByCurrentUser<
  WriteAuthorizedBy<Audit, Writer>
>;

interface TopicRow {
  number: number;
  title: string;
  body: string;
  continuation: string[];
  filed: AuthoredAudit<typeof file>;
  commentCount: number;
  lastActivityAt: number;
}

interface Comment {
  topic: TopicRow;
  text: string;
  continuation: string[];
  posted: AuthoredAudit<typeof comment>;
  editedAt?: WriteAuthorizedBy<number, typeof comment>;
  retracted?: AuthoredAudit<typeof comment>;
}

interface LinkItem {
  topic: TopicRow;
  url: string;
  kind: string;
  caption: string;
  posted: AuthoredAudit<typeof link>;
  retracted?: AuthoredAudit<typeof link>;
}

interface Mention {
  source: TopicRow;
  target: TopicRow;
}

interface Filing {
  topics: PerSpace<Default<TopicRow[], []>>;
  lastNumber: PerSpace<Default<number, 0>>;
  filedCount: PerSpace<Default<number, 0>>;
}

interface Board extends Filing {
  topics: WriteAuthorizedBy<Filing["topics"], typeof file>;
  lastNumber: WriteAuthorizedBy<Filing["lastNumber"], typeof file>;
  filedCount: WriteAuthorizedBy<Filing["filedCount"], typeof file>;
  comments: PerSpace<Default<Comment[], []>>;
  links: PerSpace<Default<LinkItem[], []>>;
  mentions: PerSpace<Default<Mention[], []>>;
  shown: PerUser<Private<Default<number, 50>>>;
  needle: PerSession<Private<Default<string, "">>>;
  query: PerSession<Private<Default<string, "">>>;
  mode: PerSession<Default<"activity" | "words", "activity">>;
  selectedNumber: PerSession<Private<Default<number, 0>>>;
  title: PerSession<Private<Default<string, "">>>;
  body: PerSession<Private<Default<string, "">>>;
  authorName: PerSession<Private<Default<string, "Guest">>>;
  commentDraft: PerSession<Private<Default<string, "">>>;
}

/** Attaches the authenticated issuer to the supplied display name. */
function audit(author: string, issuer: Principal, time: number): Audit {
  const name = author.trim();
  if (name === "") throw new Error("Enter a display name.");
  return { by: { kind: "agent", name, principal: issuer }, at: time };
}

/** Requires a live reference to this board. */
function requireTopic(topics: TopicRow[], target: TopicRow): TopicRow {
  const row = topics.find((topic) => topic === target);
  if (row === undefined) throw new Error("Topic unavailable.");
  return row;
}

// Both event and subscription frames bound each text field to 32,768 UTF-16 units.
type Filings = {
  rows: {
    author: string;
    body: string;
    continuation: string[];
    title: string;
  }[];
};
const file: (state: Filing) => Verb<Filings> = handler<Filings, Filing>(
  ({ rows }, state, { issuer, time }) => {
    let number = state.lastNumber;
    for (const row of rows) {
      const title = row.title.trim();
      if (title === "") throw new Error("A topic needs a title.");
      number += 1;
      if (!Number.isSafeInteger(number) || number < 1) {
        throw new Error("Topic number unavailable.");
      }
      state.topics.push({
        number,
        title,
        body: row.body + row.continuation.join(""),
        continuation: row.continuation,
        filed: audit(row.author, issuer, time),
        commentCount: 0,
        lastActivityAt: time,
      });
    }
    state.lastNumber = number;
    state.filedCount += rows.length;
  },
);

type Replies = {
  rows: {
    author: string;
    continuation: string[];
    removed: boolean;
    text: string;
    topic: TopicRow;
  }[];
};
type Discussion = Pick<Board, "topics" | "comments">;
const comment: (state: Discussion) => Verb<Replies> = handler<
  Replies,
  Discussion
>(
  ({ rows }, state, { issuer, time }) => {
    for (const row of rows) {
      const topic = requireTopic(state.topics, row.topic);
      const text = row.continuation.length === 0 ? row.text.trim() : row.text;
      if (text === "") throw new Error("A comment needs text.");
      const posted = audit(row.author, issuer, time);
      state.comments.push({
        topic,
        text,
        continuation: row.continuation,
        posted,
        retracted: row.removed ? posted : undefined,
      });
      if (!row.removed) topic.commentCount += 1;
      topic.lastActivityAt = time;
    }
  },
);

type Links = {
  rows: {
    author: string;
    caption: string;
    kind: string;
    removed: boolean;
    topic: TopicRow;
    url: string;
  }[];
};
type Resources = Pick<Board, "topics" | "links">;
const link: (state: Resources) => Verb<Links> = handler<Links, Resources>(
  ({ rows }, state, { issuer, time }) => {
    for (const row of rows) {
      const topic = requireTopic(state.topics, row.topic);
      const url = row.url.trim();
      if (!/^https?:\/\/[^/\s]+[^\s]*$/i.test(url)) {
        throw new Error("Enter an HTTP or HTTPS URL.");
      }
      const posted = audit(row.author, issuer, time);
      state.links.push({
        topic,
        url,
        kind: row.kind,
        caption: row.caption,
        posted,
        retracted: row.removed ? posted : undefined,
      });
      topic.lastActivityAt = time;
    }
  },
);

const mention = handler<
  { rows: { source: TopicRow; target: TopicRow }[] },
  Pick<Board, "topics" | "mentions">
>(
  ({ rows }, state) => {
    for (const row of rows) {
      const source = requireTopic(state.topics, row.source);
      const target = requireTopic(state.topics, row.target);
      if (source !== target) state.mentions.push({ source, target });
    }
  },
);

type Input = { detail: { value: string } };
const setQuery = handler<Input, Pick<Board, "query" | "needle">>(
  ({ detail }, state) => {
    state.query = detail.value;
    state.needle = detail.value.trim().toLowerCase();
  },
);
const setTitle = handler<Input, Pick<Board, "title">>(({ detail }, state) => {
  state.title = detail.value;
});
const setBody = handler<Input, Pick<Board, "body">>(({ detail }, state) => {
  state.body = detail.value;
});
const setName = handler<Input, Pick<Board, "authorName">>(
  ({ detail }, state) => {
    state.authorName = detail.value;
  },
);
const setDraft = handler<Input, Pick<Board, "commentDraft">>(
  ({ detail }, state) => {
    state.commentDraft = detail.value;
  },
);
const setMode = handler<{ mode: Board["mode"] }, Pick<Board, "mode">>(
  ({ mode }, state) => {
    state.mode = mode;
  },
);
const selectTopic = handler<
  { number: number },
  Pick<Board, "selectedNumber" | "commentDraft">
>(({ number }, state) => {
  state.selectedNumber = number;
  state.commentDraft = "";
});
const changeWindow = handler<{ more: boolean }, Pick<Board, "shown">>(
  ({ more }, state) => {
    state.shown = Math.max(50, state.shown + (more ? 50 : -50));
  },
);

/** Renders the activity window and the selected discussion side by side. */
export const Topics = pattern((state: PatternState<Board>) => {
  const {
    topics,
    shown,
    selectedNumber,
    query,
    needle,
    mode,
    authorName,
    commentDraft,
  } = state;
  const searching = mode === "words" && needle !== "";
  // Apply the mode check to the bounded window so it runs once per card.
  const activity = topics.map((topic) => ({
    topic,
    rank: topic.lastActivityAt,
  })).toSorted((a, b) => b.rank - a.rank).slice(0, shown).filter((_row) =>
    !searching
  );
  const textHits = searchText(topics, needle, {
    fields: (row) => [row.title, row.body],
    weights: [2, 1],
    prefix: true,
  }).slice(0, shown).filter((_row) => searching);
  const selected = topics.filter((topic) => topic.number === selectedNumber)
    .slice(0, 1);
  const comments = state.comments.filter((row) =>
    row.topic.number === selectedNumber && row.retracted === undefined
  ).slice(0, 4096);
  const links = state.links.filter((row) =>
    row.topic.number === selectedNumber && row.retracted === undefined
  ).slice(0, 4096);
  const mentionedBy = state.mentions.filter((row) =>
    row.target.number === selectedNumber
  ).slice(0, 200);
  const choose = selectTopic(state);
  const switchMode = setMode(state);
  const resize = changeWindow(state);
  const submit = file(state);
  const post = comment(state);
  return {
    file: submit,
    comment: post,
    link: link(state),
    mention: mention(state),
    changeWindow: resize,
    selectTopic: choose,
    [UI]: (
      <section style="max-width:1200px;margin:0 auto;padding:20px;color:#19334a">
        <header style="display:flex;align-items:center;gap:12px">
          <h1>Topics</h1>
          <strong style="background-color:#e5f4ef;padding:6px;border-radius:8px">
            {state.filedCount} filed
          </strong>
          <button
            type="button"
            aria-pressed={mode === "activity"}
            onClick={() => switchMode({ mode: "activity" })}
          >
            Activity
          </button>
          <button
            type="button"
            aria-pressed={mode === "words"}
            onClick={() => switchMode({ mode: "words" })}
          >
            Words
          </button>
          <cf-input
            aria-label="Search"
            placeholder="Search titles and bodies"
            value={query}
            oncf-input={setQuery(state)}
          />
          <cf-input
            aria-label="Display name"
            value={authorName}
            oncf-input={setName(state)}
          />
        </header>
        <details style="padding:12px;background-color:#f1f5fa">
          <summary>New Topic</summary>
          <cf-input
            aria-label="Title"
            placeholder="Title"
            value={state.title}
            oncf-input={setTitle(state)}
          />
          <cf-input
            aria-label="Body"
            placeholder="Body"
            value={state.body}
            oncf-input={setBody(state)}
          />
          <button
            type="button"
            onClick={() =>
              submit({
                rows: [{
                  author: authorName,
                  body: state.body,
                  continuation: [],
                  title: state.title,
                }],
              })}
          >
            File Topic
          </button>
        </details>
        <div style="display:flex;gap:24px;margin-top:16px">
          <aside style="width:40%;max-height:75vh;overflow:auto">
            <button type="button" onClick={() => resize({ more: true })}>
              Show More (+50)
            </button>
            <button type="button" onClick={() => resize({ more: false })}>
              Show Fewer (-50)
            </button>
            <ul style="padding:0">
              {activity.map(({ topic }) => (
                <li>
                  <button
                    type="button"
                    style="width:100%;text-align:left;padding:10px;background-color:#f1f5fa;border-width:0;margin-bottom:4px"
                    onClick={() => choose({ number: topic.number })}
                  >
                    #{topic.number} {topic.title} · {topic.commentCount}{" "}
                    comments
                  </button>
                </li>
              ))}
              {textHits.map((hit) => (
                <li>
                  <button
                    type="button"
                    style="width:100%;text-align:left;padding:10px;background-color:#f1f5fa;border-width:0;margin-bottom:4px"
                    onClick={() => choose({ number: hit.row.number })}
                  >
                    #{hit.row.number} {hit.row.title} · {hit.row.commentCount}
                    {" "}
                    comments
                  </button>
                </li>
              ))}
            </ul>
          </aside>
          <article style="width:60%;max-height:75vh;overflow:auto">
            {selectedNumber === 0 && (
              <p>Select a topic to read the discussion.</p>
            )}
            {selected.map((topic) => (
              <div>
                <h2>#{topic.number} {topic.title}</h2>
                <strong>{topic.filed.by.name}</strong>
                <p style="white-space:pre-wrap;line-height:1.5">
                  {topic.body.slice(0, 32768)}
                  {topic.continuation.join("")}
                </p>
                <cf-input
                  aria-label="Comment"
                  placeholder="Add a comment"
                  value={commentDraft}
                  oncf-input={setDraft(state)}
                />
                <button
                  type="button"
                  onClick={() =>
                    post({
                      rows: [{
                        author: authorName,
                        removed: false,
                        text: commentDraft,
                        continuation: [],
                        topic,
                      }],
                    })}
                >
                  Post Comment
                </button>
              </div>
            ))}
            {selectedNumber !== 0 && <h3>Links</h3>}
            <ul>
              {links.map((item) => (
                <li>
                  <strong>{item.caption || item.kind}</strong>{" "}
                  <code>{item.url}</code>
                </li>
              ))}
            </ul>
            {selectedNumber !== 0 && <h3>Mentioned By</h3>}
            <ul>
              {mentionedBy.map((edge) => (
                <li>
                  <button
                    type="button"
                    onClick={() => choose({ number: edge.source.number })}
                  >
                    #{edge.source.number} {edge.source.title}
                  </button>
                </li>
              ))}
            </ul>
            {selectedNumber !== 0 && <h3>Comments</h3>}
            <ol>
              {comments.map((row) => (
                <li>
                  <strong>{row.posted.by.name}</strong>
                  <p style="white-space:pre-wrap">
                    {row.text}
                    {row.continuation.join("")}
                  </p>
                </li>
              ))}
            </ol>
          </article>
        </div>
      </section>
    ),
  };
});
