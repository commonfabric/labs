// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Collaborative Markdown editor with discussions anchored to committed text. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type Principal,
  type Text,
  type TextRange,
  UI,
} from "@commonfabric/pattern-language";

/** A thread remains attached to its selected passage through edits. */
interface Thread {
  /** Stable number for callers across deletions. */
  id: number;

  /** Signed principal who can remove the thread. */
  author: Principal;

  /** Selection in the collaborative document. */
  range: TextRange;

  /** Trimmed opening post. */
  body: string;

  /** Whether discussion has ended. */
  resolved: boolean;
}

/** A response attached by row identity. */
interface Reply {
  /** The thread that owns this response. */
  thread: Thread;

  /** Signed principal who replied. */
  author: Principal;

  /** Trimmed response. */
  body: string;
}

/** The editor and its comment composers share only committed changes. */
interface Note {
  /** Heading shown above the document. */
  title: PerSpace<Default<string, "">>;

  /** Shared Markdown source. */
  content: PerSpace<Default<Text, "">>;

  /** Anchored comments in posting order. */
  comments: PerSpace<Default<Thread[], []>>;

  /** Responses in posting order. */
  replies: PerSpace<Default<Reply[], []>>;

  /** Last issued thread number. */
  lastId: PerSpace<Default<number, 0>>;

  /** First code unit of this tab's selection. */
  from: PerSession<Default<number, 0>>;

  /** Exclusive end of this tab's selection. */
  to: PerSession<Default<number, 0>>;

  /** Committed version against which the offsets were selected. */
  version: PerSession<Default<number, 0>>;

  /** Local edits ahead of the selection prevent anchoring it. */
  waiting: PerSession<Default<boolean, false>>;

  /** Unposted opening message. */
  draft: PerSession<Default<string, "">>;

  /** Thread number for this tab's reply composer. */
  target: PerSession<Default<number, 0>>;

  /** Unposted response. */
  reply: PerSession<Default<string, "">>;
}

/** A text input's value after an edit. */
type Edit = { detail: { value: string } };

const editContent = handler<Edit, Pick<Note, "content">>(({ detail }, s) => {
  s.content.applyChanges([{
    from: 0,
    to: s.content.length,
    insert: detail.value,
  }]);
});

const prepend = handler<{ text: string }, Pick<Note, "content">>(
  ({ text }, s) => {
    s.content.applyChanges([{ from: 0, to: 0, insert: text }]);
  },
);

const setTitle = handler<{ title: string }, Pick<Note, "title">>(
  ({ title }, s) => {
    s.title = title;
  },
);

const editTitle = handler<{ value: string }, Pick<Note, "title">>(
  ({ value }, s) => {
    s.title = value;
  },
);

const selectText = handler<
  { from: number; to: number; version: number; hasUnconfirmedBefore: boolean },
  Pick<Note, "from" | "to" | "version" | "waiting">
>((e, s) => {
  s.from = e.from;
  s.to = e.to;
  s.version = e.version;
  s.waiting = e.hasUnconfirmedBefore;
});

/** A native textarea reports its event type and current text. */
type DraftInput = { type?: string; value?: string };

const writeComment = handler<DraftInput, Pick<Note, "draft">>(
  (evt, s) => {
    if (evt.value !== undefined) s.draft = evt.value;
  },
);

const addComment = handler<
  { body: string },
  Pick<
    Note,
    | "content"
    | "from"
    | "to"
    | "version"
    | "waiting"
    | "comments"
    | "lastId"
    | "draft"
  >
>(({ body }, s, { issuer }) => {
  const text = body.trim();
  if (text === "") throw new Error("Enter a comment.");
  if (s.waiting || s.from < 0 || s.from >= s.to) {
    throw new Error("Select a committed passage.");
  }
  const id = s.lastId + 1;
  if (!Number.isSafeInteger(id)) throw new Error("Comment number unavailable.");
  s.lastId = id;
  s.comments.push({
    id,
    author: issuer,
    range: s.content.range(s.from, s.to, s.version),
    body: text,
    resolved: false,
  });
  s.from = 0;
  s.to = 0;
  s.draft = "";
});

/** Finds the thread or refuses an action that outlived it. */
function thread(comments: Thread[], id: number): Thread {
  const row = comments.find((item) => item.id === id);
  if (row === undefined) throw new Error("Comment unavailable.");
  return row;
}

const startReply = handler<
  { id: number },
  Pick<Note, "target" | "reply">
>(({ id }, s) => {
  s.target = id;
  s.reply = "";
});

const writeReply = handler<DraftInput, Pick<Note, "reply">>((evt, s) => {
  if (evt.value !== undefined) s.reply = evt.value;
});

const replyToComment = handler<
  { id: number; body: string },
  Pick<Note, "comments" | "replies" | "target" | "reply">
>(({ id, body }, s, { issuer }) => {
  const parent = thread(s.comments, id);
  const text = body.trim();
  if (text === "") throw new Error("Enter a reply.");
  s.replies.push({ thread: parent, author: issuer, body: text });
  if (s.target === id) {
    s.target = 0;
    s.reply = "";
  }
});

const setResolved = handler<
  { id: number; resolved: boolean },
  Pick<Note, "comments">
>(({ id, resolved }, s) => {
  const row = thread(s.comments, id);
  row.resolved = resolved;
});

const deleteComment = handler<
  { id: number },
  Pick<Note, "comments" | "replies">
>(({ id }, s, { issuer }) => {
  const row = thread(s.comments, id);
  if (row.author !== issuer) {
    throw new Error("Only the author can delete this comment.");
  }
  for (const reply of s.replies.filter((item) => item.thread === row)) {
    s.replies.remove(reply);
  }
  s.comments.remove(row);
});

/** Ends a long summary at the last word boundary in the final 50 characters. */
function summary(content: string): string {
  const text = content.trim();
  if (text.length <= 200) return text;
  const prefix = text.slice(0, 200);
  const space = prefix.lastIndexOf(" ");
  return (space > 150 ? prefix.slice(0, space) : prefix) + "...";
}

/** Binds the editor, highlights, and excerpts to the same text field. */
export default pattern((s: PatternState<Note>, { viewer }) => {
  const content = s.content.slice(0);
  const post = addComment(s);
  const select = selectText(s);
  const remove = deleteComment(s);
  const resolve = setResolved(s);
  const respond = replyToComment(s);
  const compose = startReply(s);
  return {
    title: s.title,
    content,
    summary: summary(content),
    grep: (q: { query: string }) =>
      content.split("\n").filter((line) => line.includes(q.query)),
    version: s.content.version,
    comments: s.comments.map((row) => ({
      id: row.id,
      body: row.body,
      resolved: row.resolved,
      from: row.range.from,
      to: row.range.to,
    })),
    replies: s.replies.map((item) => ({ id: item.thread.id, body: item.body })),
    editContent: editContent(s),
    prepend: prepend(s),
    setTitle: setTitle(s),
    selectText: select,
    addComment: post,
    deleteComment: remove,
    setResolved: resolve,
    replyToComment: respond,
    [UI]: (
      <cf-screen style="max-width:60rem;margin:auto;padding:16px">
        <cf-vstack gap="3">
          <input
            aria-label="Note title"
            placeholder="Note title..."
            value={s.title}
            onChange={editTitle(s)}
          />
          <cf-code-editor
            aria-label="Note content"
            language="text/markdown"
            wordWrap
            $value={s.content}
            highlights={s.comments.map((row) => ({
              range: row.range,
              active: s.target === row.id,
            }))}
            oncf-change={select}
          />
          <h2>Comments</h2>
          <textarea
            aria-label="Comment"
            placeholder="Comment on a selection"
            value={s.draft}
            onInput={writeComment(s)}
          />
          <cf-button
            role="button"
            disabled={s.waiting || s.from >= s.to || s.draft.trim() === ""}
            onClick={() => post({ body: s.draft })}
          >
            Post comment
          </cf-button>
          {s.comments.map((row) => (
            <article>
              <blockquote role="blockquote">
                {s.content.slice(row.range.from, row.range.to)}
              </blockquote>
              <p>
                <strong>#{row.id}</strong> {row.body}
              </p>
              <cf-hstack gap="2">
                {s.target !== row.id && (
                  <cf-button
                    role="button"
                    onClick={() => compose({ id: row.id })}
                  >
                    Reply
                  </cf-button>
                )}
                <cf-button
                  role="button"
                  onClick={() =>
                    resolve({ id: row.id, resolved: !row.resolved })}
                >
                  {row.resolved ? "Reopen" : "Resolve"}
                </cf-button>
                {viewer === row.author && (
                  <cf-button
                    role="button"
                    color="danger"
                    onClick={() => remove({ id: row.id })}
                  >
                    Delete
                  </cf-button>
                )}
              </cf-hstack>
              {s.target === row.id && (
                <cf-vstack gap="2">
                  <textarea
                    aria-label="Reply"
                    value={s.reply}
                    onInput={writeReply(s)}
                  />
                  <cf-button
                    role="button"
                    disabled={s.reply.trim() === ""}
                    onClick={() => respond({ id: row.id, body: s.reply })}
                  >
                    Post reply
                  </cf-button>
                  <cf-button role="button" onClick={() => compose({ id: 0 })}>
                    Cancel
                  </cf-button>
                </cf-vstack>
              )}
            </article>
          ))}
          {s.replies.length > 0 && <h2>Replies</h2>}
          {s.replies.map((item) => (
            <article>
              <strong>Reply to #{item.thread.id} {item.thread.body}</strong>
              <p role="comment">{item.body}</p>
            </article>
          ))}
        </cf-vstack>
      </cf-screen>
    ),
  };
});
