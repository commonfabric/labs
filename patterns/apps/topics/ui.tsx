// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A numbered discussion board with shared activity and session-local drafts. */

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
  bodyEdit?: AuthoredAudit<typeof revise>;
  titleEdit?: AuthoredAudit<typeof revise>;
  commentCount: number;
  lastActivityAt: number;
}

interface Comment {
  topic: TopicRow;
  text: string;
  continuation: string[];
  posted: AuthoredAudit<typeof comment>;
  editedAt?: WriteAuthorizedBy<number, typeof comment>;
  retracted?: AuthoredAudit<readonly [typeof comment, typeof retractComment]>;
}

interface LinkItem {
  topic: TopicRow;
  url: string;
  kind: string;
  caption: string;
  posted: AuthoredAudit<typeof link>;
  retracted?: AuthoredAudit<readonly [typeof link, typeof retractLink]>;
}

interface Mention {
  source: TopicRow;
  target: TopicRow;
}

interface Filing {
  revision?: PerSpace<number>;
  topics: PerSpace<WriteAuthorizedBy<Default<TopicRow[], []>, typeof file>>;
  lastNumber: PerSpace<WriteAuthorizedBy<Default<number, 0>, typeof file>>;
  filedCount: PerSpace<WriteAuthorizedBy<Default<number, 0>, typeof file>>;
}

interface Board extends Filing {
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
  url: PerSession<Private<Default<string, "">>>;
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
    state.revision = (state.revision ?? 0) + 1;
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

type Revision = {
  continuation?: string[];
  topic: TopicRow;
  text: string;
  body: boolean;
  author: string;
};
type BoardTopics = Pick<Board, "topics" | "revision">;
const revise: (state: BoardTopics) => Verb<Revision> = handler<
  Revision,
  BoardTopics
>(
  ({ topic, text, body, author, continuation }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    const row = requireTopic(state.topics, topic);
    const stamp = audit(author, issuer, time);
    if (body) {
      row.continuation = continuation ?? [];
      row.body = text + row.continuation.join("");
      row.bodyEdit = stamp;
    } else {
      const title = text.trim();
      if (title === "") throw new Error("A topic needs a title.");
      row.title = title;
      row.titleEdit = stamp;
    }
    row.lastActivityAt = time;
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
type Discussion = Pick<Board, "topics" | "revision" | "comments">;
type RemoveComment = { item: Comment; author: string };
const retractComment: (state: Discussion) => Verb<RemoveComment> = handler<
  RemoveComment,
  Discussion
>(
  ({ item, author }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    if (!state.comments.includes(item) || item.retracted !== undefined) {
      throw new Error("Choose a live comment.");
    }
    const topic = requireTopic(state.topics, item.topic);
    item.retracted = audit(author, issuer, time);
    topic.commentCount -= 1;
    topic.lastActivityAt = time;
  },
);

const comment: (state: Discussion) => Verb<Replies> = handler<
  Replies,
  Discussion
>(
  ({ rows }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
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
type Resources = Pick<Board, "topics" | "revision" | "links">;
type RemoveLink = { item: LinkItem; author: string };
const retractLink: (state: Resources) => Verb<RemoveLink> = handler<
  RemoveLink,
  Resources
>(
  ({ item, author }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
    if (!state.links.includes(item) || item.retracted !== undefined) {
      throw new Error("Choose a live link.");
    }
    const topic = requireTopic(state.topics, item.topic);
    item.retracted = audit(author, issuer, time);
    topic.lastActivityAt = time;
  },
);

const link: (state: Resources) => Verb<Links> = handler<Links, Resources>(
  ({ rows }, state, { issuer, time }) => {
    state.revision = (state.revision ?? 0) + 1;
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

type References = Pick<Board, "topics" | "revision" | "mentions">;

const citeTopic = handler<{ number: number; target: TopicRow }, References>(
  ({ number, target }, state) => {
    state.revision = (state.revision ?? 0) + 1;
    const source = state.topics.find((row) => row.number === number);
    if (source === undefined) throw new Error("Topic unavailable.");
    requireTopic(state.topics, target);
    if (
      !state.mentions.some((edge) =>
        edge.source === source && edge.target === target
      )
    ) {
      state.mentions.push({ source, target });
    }
  },
);

const mention = handler<
  { rows: { source: TopicRow; target: TopicRow }[] },
  Pick<Board, "topics" | "revision" | "mentions">
>(
  ({ rows }, state) => {
    state.revision = (state.revision ?? 0) + 1;
    for (const row of rows) {
      const source = requireTopic(state.topics, row.source);
      const target = requireTopic(state.topics, row.target);
      state.mentions.push({ source, target });
    }
  },
);

const unmention = handler<
  { edge: Mention },
  Pick<Board, "mentions" | "revision">
>(
  ({ edge }, state) => {
    state.revision = (state.revision ?? 0) + 1;
    if (state.mentions.includes(edge)) state.mentions.remove(edge);
  },
);

type Input = { detail: { value: string } };
const setUrl = handler<Input, Pick<Board, "url">>(({ detail }, state) => {
  state.url = detail.value;
});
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
  Pick<Board, "selectedNumber" | "commentDraft" | "url">
>(({ number }, state) => {
  state.selectedNumber = number;
  state.commentDraft = "";
  state.url = "";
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
  // Keep computed lists inside the UI. A shared computation before the
  // return makes the compiler emit singleton arrays instead of keyed views.
  const cite = citeTopic(state);
  const undo = unmention(state);
  const addLink = link(state);
  const update = revise(state);
  const dropComment = retractComment(state);
  const dropLink = retractLink(state);
  const choose = selectTopic(state);
  const switchMode = setMode(state);
  const resize = changeWindow(state);
  const submit = file(state);
  const post = comment(state);
  return {
    topics: state.topics.map((row) => ({
      author: row.filed.by.name,
      body: row.continuation.length === 0
        ? row.body
        : row.body.slice(0, row.body.length - row.continuation.join("").length),
      continuation: row.continuation,
      issuer: row.filed.by.principal,
      number: row.number,
      title: row.title,
    })),
    comments: state.comments.filter((row) => row.retracted === undefined).map((
      row,
    ) => ({
      author: row.posted.by.name,
      continuation: row.continuation,
      issuer: row.posted.by.principal,
      text: row.text,
      topic: row.topic,
    })),
    // A single subscription can wake clients for edits anywhere on the board.
    revision: state.revision ?? 0,
    // Page the stored rows first. A page of retracted rows can be empty
    // even when later pages contain live discussions.
    threads: (start: number) => ({
      next: start + 512 < state.topics.length ? start + 512 : 0,
      rows: state.topics.slice(start, start + 512).map((row) => ({
        address: row,
        value: {
          activity: row.lastActivityAt,
          author: row.filed.by.name,
          body: row.continuation.length === 0 ? row.body : row.body.slice(
            0,
            row.body.length - row.continuation.join("").length,
          ),
          continuation: row.continuation,
          filed: row.filed.at,
          number: row.number,
          title: row.title,
        },
      })),
    }),
    replies: (start: number) => ({
      next: start + 512 < state.comments.length ? start + 512 : 0,
      rows: state.comments.slice(start, start + 512).filter((row) =>
        row.retracted === undefined
      ).map((row) => ({
        address: row,
        value: {
          author: row.posted.by.name,
          continuation: row.continuation,
          posted: row.posted.at,
          text: row.text,
          topic: row.topic,
        },
      })),
    }),
    links: (start: number) => ({
      next: start + 512 < state.links.length ? start + 512 : 0,
      rows: state.links.slice(start, start + 512).filter((row) =>
        row.retracted === undefined
      ).map((row) => ({
        address: row,
        value: {
          author: row.posted.by.name,
          caption: row.caption,
          kind: row.kind,
          posted: row.posted.at,
          topic: row.topic,
          url: row.url,
        },
      })),
    }),
    mentions: (start: number) => ({
      next: start + 512 < state.mentions.length ? start + 512 : 0,
      rows: state.mentions.slice(start, start + 512).map((row) => ({
        address: row,
        value: { source: row.source, target: row.target },
      })),
    }),
    retractLink: dropLink,
    retractComment: dropComment,
    cite,
    unmention: undo,
    update,
    file: submit,
    comment: post,
    link: addLink,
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
            {state.filedCount > shown && (
              <button
                type="button"
                onClick={() => resize({ more: true })}
              >
                Show More (+50)
              </button>
            )}
            {shown > 50 && (
              <button
                type="button"
                onClick={() => resize({ more: false })}
              >
                Show Fewer (-50)
              </button>
            )}
            <ul style="padding:0">
              {topics.map((topic) => ({
                topic,
                rank: topic.lastActivityAt,
              })).toSorted((a, b) => b.rank - a.rank).slice(0, shown).filter((
                _row,
              ) => mode !== "words" || needle === "").map(({ topic }) => (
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
              {searchText(topics, needle, {
                fields: (row) => [row.title, row.body],
                weights: [2, 1],
                prefix: true,
              }).slice(0, shown).filter((_row) =>
                mode === "words" && needle !== ""
              ).map((hit) => (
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
            {topics.filter((topic) => topic.number === selectedNumber)
              .slice(0, 1).map((topic) => (
                <div>
                  <h2>#{topic.number} {topic.title}</h2>
                  <strong>{topic.filed.by.name}</strong>
                  <p style="white-space:pre-wrap;line-height:1.5">
                    {topic.continuation.length === 0
                      ? topic.body
                      : topic.body.slice(
                        0,
                        topic.body.length - topic.continuation.join("").length,
                      )}
                    {topic.continuation.join("")}
                  </p>
                  {topic.bodyEdit !== undefined && (
                    <small>
                      Body edited by {topic.bodyEdit.by.name} at{" "}
                      {topic.bodyEdit.at}
                    </small>
                  )}
                  {topic.titleEdit !== undefined && (
                    <small>Title edited by {topic.titleEdit.by.name}</small>
                  )}
                  <details>
                    <summary>Edit from the title and body fields above</summary>
                    <button
                      type="button"
                      onClick={() =>
                        update({
                          topic,
                          author: authorName,
                          text: state.title,
                          body: false,
                        })}
                    >
                      Update title
                    </button>
                    <button
                      type="button"
                      onClick={() =>
                        update({
                          topic,
                          author: authorName,
                          text: state.body,
                          body: true,
                        })}
                    >
                      Update body
                    </button>
                  </details>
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
                  <cf-input
                    aria-label="Link URL"
                    value={state.url}
                    oncf-input={setUrl(state)}
                  />
                  <button
                    type="button"
                    onClick={() =>
                      addLink({
                        rows: [{
                          topic,
                          author: authorName,
                          url: state.url,
                          kind: "web",
                          caption: "",
                          removed: false,
                        }],
                      })}
                  >
                    Add link
                  </button>
                </div>
              ))}
            {selectedNumber !== 0 && (
              <details>
                <summary>Mention a topic</summary>
                {topics.slice(0, shown).map((target) => (
                  <button
                    type="button"
                    onClick={() => cite({ number: selectedNumber, target })}
                  >
                    Mention #{target.number} {target.title}
                  </button>
                ))}
              </details>
            )}
            {selectedNumber !== 0 && <h3>Links</h3>}
            <ul>
              {state.links.filter((row) =>
                row.topic.number === selectedNumber &&
                row.retracted === undefined
              ).slice(0, 4096).map((item) => (
                <li>
                  <strong>{item.caption || item.kind}</strong>{" "}
                  <code>{item.url}</code>
                  <button
                    type="button"
                    onClick={() => dropLink({ item: item, author: authorName })}
                  >
                    Retract link
                  </button>
                </li>
              ))}
            </ul>
            {state.mentions.filter((edge) =>
              edge.source.number === selectedNumber
            ).slice(0, 200).map((edge) => (
              <button
                type="button"
                onClick={() => undo({ edge })}
              >
                Unmention #{edge.target.number}
              </button>
            ))}
            {selectedNumber !== 0 && <h3>Mentioned By</h3>}
            <ul>
              {state.mentions.filter((row) =>
                row.target.number === selectedNumber &&
                row.source !== row.target
              ).slice(0, 200).map((edge) => (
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
            {state.links.filter((row) =>
              row.topic.number === selectedNumber && row.retracted !== undefined
            ).slice(0, 200).map((row) => (
              <small>
                Link retracted by{" "}
                {row.retracted === undefined ? "" : row.retracted.by.name}
              </small>
            ))}
            {state.comments.filter((row) =>
              row.topic.number === selectedNumber && row.retracted !== undefined
            ).slice(0, 200).map((row) => (
              <small>
                Comment retracted by{" "}
                {row.retracted === undefined ? "" : row.retracted.by.name}
              </small>
            ))}
            {selectedNumber !== 0 && <h3>Comments</h3>}
            <ol>
              {state.comments.filter((row) =>
                row.topic.number === selectedNumber &&
                row.retracted === undefined
              ).slice(0, 4096).map((row) => (
                <li>
                  <strong>{row.posted.by.name}</strong>
                  <p style="white-space:pre-wrap">
                    {row.text}
                    {row.continuation.join("")}
                  </p>
                  <button
                    type="button"
                    onClick={() =>
                      dropComment({ item: row, author: authorName })}
                  >
                    Retract comment
                  </button>
                </li>
              ))}
            </ol>
          </article>
        </div>
      </section>
    ),
  };
});
