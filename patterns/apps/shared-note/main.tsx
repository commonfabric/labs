// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Shares a Markdown document and keeps each viewer's editor mode local. */

import {
  anchorsOf,
  type AuthoredForCurrentUser,
  type Default,
  type FieldAnchors,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type Profile,
  type Text,
  type TextRange,
  UI,
} from "@commonfabric/pattern-language";

/** Unpublished text visible only to the signed viewer. */
type Draft = PerSession<Default<string, "">>;

/** A thread's opening post and its shared resolution state. */
interface Comment {
  /** Monotonic number scoped to this document, never reused after deletion. */
  id: number;

  /** Signed principal with permission to delete the thread. */
  author: Principal;

  /** Display label at posting time. */
  authorName: string;

  /** Text selected in the document, when the author selected a passage. */
  range?: TextRange;

  /** Excerpt supplied by the commenter, empty for a general comment. */
  quote: string;

  /** Posted text with surrounding whitespace removed. */
  body: string;

  /** The label of this mark names the writer where a post carries authorship. */
  posted?: AuthoredForCurrentUser<boolean>;

  /** Whether the discussion still needs attention. */
  status: "open" | "resolved";

  /** Handler clock at posting time. */
  createdAt: number;
}

/** A response kept with its parent until the thread is deleted. */
interface Reply {
  /** Reference to the opening post. */
  comment: Comment;

  /** Signed principal who posted this response. */
  author: Principal;

  /** Display label at posting time. */
  authorName: string;

  /** Posted text with surrounding whitespace removed. */
  body: string;

  /** The label of this mark names the writer where a post carries authorship. */
  posted?: AuthoredForCurrentUser<boolean>;

  /** Handler clock at posting time. */
  createdAt: number;
}

/** One document per installation. */
interface Note {
  /** Heading independent of any Markdown headings. */
  title: PerSpace<Default<string, "Untitled note">>;

  /** The editor binds the writable input for this stored Text field. */
  content: PerSpace<Default<Text, "">>;

  /** First code unit of a selection for the comment being composed. */
  selectionFrom: PerSession<Default<number, 0>>;

  /** Exclusive end of the selection, or zero when there is none. */
  selectionTo: PerSession<Default<number, 0>>;

  /** Committed version against which both offsets were selected. */
  selectionVersion: PerSession<Default<number, 0>>;

  /** Prevents posting against offsets changed by a pending local edit. */
  waiting: PerSession<Default<boolean, false>>;

  /** Open and resolved threads in posting order. */
  comments: PerSpace<Default<Comment[], []>>;

  /** Responses in posting order across threads. */
  replies: PerSpace<Default<Reply[], []>>;

  /** Highest assigned thread number, including deleted threads. */
  lastId: PerSpace<Default<number, 0>>;

  /** The display names that editors can show beside live carets. */
  profiles: PerSpace<Default<Profile[], []>>;

  /** Label for future posts by this viewer. */
  displayName: PerUser<Default<string, "">>;

  /** Excerpt for the next comment. */
  quote: Draft;

  /** Unposted comment in this tab. */
  commentDraft: Draft;

  /** Thread expanded in this tab, defaulting to the newest post. */
  expanded: PerSession<Default<number, 0>>;

  /** Selected thread number, or zero when the composer is closed. */
  replyTarget: PerSession<Default<number, 0>>;

  /** Unposted reply in this tab. */
  replyDraft: Draft;

  /** Whether this tab is reading the rendered document. */
  preview: PerSession<Default<boolean, false>>;
}

/** The text control's complete value after one edit. */
type Input = { detail: { value: string } };

const editTitle = handler<Input, Pick<Note, "title">>(({ detail }, state) => {
  state.title = detail.value;
});

const selectText = handler<
  { from: number; to: number; version: number; hasUnconfirmedBefore: boolean },
  Pick<Note, "selectionFrom" | "selectionTo" | "selectionVersion" | "waiting">
>((event, state) => {
  state.selectionFrom = event.from;
  state.selectionTo = event.to;
  state.selectionVersion = event.version;
  state.waiting = event.hasUnconfirmedBefore;
});

/** Starts a comment from two existing anchor IDs supplied by another tool. */
const selectAnchors = handler<
  { start: string; end: string },
  Pick<
    Note,
    "content" | "selectionFrom" | "selectionTo" | "selectionVersion" | "waiting"
  >
>((event, state) => {
  const positions: FieldAnchors = anchorsOf(state.content);
  const from = positions.get(event.start);
  const to = positions.get(event.end);
  if (from === undefined || to === undefined || from >= to) {
    throw new Error("The anchored passage is unavailable.");
  }
  state.selectionFrom = from;
  state.selectionTo = to;
  state.selectionVersion = state.content.version;
  state.waiting = false;
});

const togglePreview = handler<void, Pick<Note, "preview">>((_, state) => {
  state.preview = !state.preview;
});

const setTitle = handler<{ title: string }, Pick<Note, "title">>(
  ({ title }, state) => {
    state.title = title;
  },
);

const setContent = handler<{ content: string }, Pick<Note, "content">>(
  ({ content }, state) => {
    state.content.applyChanges([{
      from: 0,
      to: state.content.length,
      insert: content,
    }]);
  },
);

const appendLine = handler<{ text: string }, Pick<Note, "content">>(
  ({ text }, state) => {
    const current = state.content;
    const separator: string = current === "" || current.endsWith("\n")
      ? ""
      : "\n";
    state.content.applyChanges([{
      from: current.length,
      to: current.length,
      insert: separator + text,
    }]);
  },
);

const prependLine = handler<{ text: string }, Pick<Note, "content">>(
  ({ text }, state) => {
    const separator: string = state.content === "" || text.endsWith("\n")
      ? ""
      : "\n";
    state.content.applyChanges([{ from: 0, to: 0, insert: text + separator }]);
  },
);

const replaceText = handler<
  { old: string; new: string },
  Pick<Note, "content">
>((event, state) => {
  const text = state.content;
  const start = text.lastIndexOf(event.old);
  if (
    event.old === "" || start < 0 ||
    (start > 0 && text.lastIndexOf(event.old, start - 1) >= 0)
  ) {
    throw new Error("Choose a passage that occurs exactly once.");
  }
  state.content.applyChanges([{
    from: start,
    to: start + event.old.length,
    insert: event.new,
  }]);
});

const editName = handler<Input, Pick<Note, "displayName" | "profiles">>(
  ({ detail }, state, { issuer }) => {
    state.displayName = detail.value;
    const profile = state.profiles.find((row) => row.principal === issuer);
    const displayName = detail.value.trim();
    if (profile === undefined) {
      state.profiles.push({ principal: issuer, displayName });
    } else {
      profile.displayName = displayName;
    }
  },
);

const editQuote = handler<Input, Pick<Note, "quote">>(({ detail }, state) => {
  state.quote = detail.value;
});

const editComment = handler<Input, Pick<Note, "commentDraft">>(
  ({ detail }, state) => {
    state.commentDraft = detail.value;
  },
);

const editReply = handler<Input, Pick<Note, "replyDraft">>(
  ({ detail }, state) => {
    state.replyDraft = detail.value;
  },
);

/** Finds a live thread by its public number or refuses a stale action. */
function thread(comments: Comment[], id: number): Comment {
  const comment = comments.find((row) => row.id === id);
  if (comment === undefined) throw new Error("Comment unavailable.");
  return comment;
}

const addComment = handler<
  { body: string; quote: string },
  Pick<
    Note,
    | "comments"
    | "lastId"
    | "displayName"
    | "commentDraft"
    | "quote"
    | "content"
    | "selectionFrom"
    | "selectionTo"
    | "selectionVersion"
    | "waiting"
  >
>(({ body, quote }, state, { issuer, time }) => {
  const text = body.trim();
  if (text === "") throw new Error("Enter a comment.");
  const id = state.lastId + 1;
  if (!Number.isSafeInteger(id)) throw new Error("Comment number unavailable.");
  state.lastId = id;
  if (state.waiting) throw new Error("Wait for edits to finish.");
  // Read the session version even when local prediction has no text
  // snapshot. The client sends the session fields observed by the handler.
  const version = state.selectionVersion;
  state.comments.push({
    range: state.selectionFrom < state.selectionTo &&
        (state.content.version > 0 || state.content.length > 0)
      ? state.content.range(
        state.selectionFrom,
        state.selectionTo,
        version,
      )
      : undefined,
    id,
    author: issuer,
    authorName: state.displayName.trim() || "Guest",
    quote: state.selectionFrom < state.selectionTo ? "" : quote.trim(),
    body: text,
    posted: true,
    status: "open",
    createdAt: time,
  });
  state.commentDraft = "";
  state.quote = "";
  state.selectionFrom = 0;
  state.selectionTo = 0;
});

const selectReply = handler<
  { id: number; compose: boolean },
  Pick<Note, "expanded" | "replyTarget" | "replyDraft">
>(({ id, compose }, state) => {
  state.expanded = id;
  state.replyTarget = compose ? id : 0;
  state.replyDraft = "";
});

const replyToComment = handler<
  { id: number; body: string },
  Pick<
    Note,
    "comments" | "replies" | "displayName" | "replyTarget" | "replyDraft"
  >
>(({ id, body }, state, { issuer, time }) => {
  const comment = thread(state.comments, id);
  const text = body.trim();
  if (text === "") throw new Error("Enter a reply.");
  state.replies.push({
    comment,
    author: issuer,
    authorName: state.displayName.trim() || "Guest",
    body: text,
    posted: true,
    createdAt: time,
  });
  if (state.replyTarget === id) {
    state.replyTarget = 0;
    state.replyDraft = "";
  }
});

const resolveComment = handler<{ id: number }, Pick<Note, "comments">>(
  ({ id }, state) => {
    const comment = thread(state.comments, id);
    comment.status = "resolved";
  },
);

const reopenComment = handler<{ id: number }, Pick<Note, "comments">>(
  ({ id }, state) => {
    const comment = thread(state.comments, id);
    comment.status = "open";
  },
);

const deleteComment = handler<
  { id: number },
  Pick<Note, "comments" | "replies">
>(({ id }, state, { issuer }) => {
  const comment = thread(state.comments, id);
  if (issuer !== comment.author) {
    throw new Error("Only the author can delete this comment.");
  }
  for (const reply of state.replies.filter((row) => row.comment === comment)) {
    state.replies.remove(reply);
  }
  state.comments.remove(comment);
});

/** Shows the shared note and binds its edits to the same Markdown source. */
export default pattern((state: PatternState<Note>, { viewer }) => {
  const markdown = state.content.slice(0);
  const post = addComment(state);
  const reply = replyToComment(state);
  const select = selectReply(state);
  const statusButton =
    "font-size:14px;color:#16675e;background:transparent;border:0;cursor:pointer;padding:6px 10px";
  const resolve = resolveComment(state);
  const reopen = reopenComment(state);
  const remove = deleteComment(state);
  const focused = state.expanded || state.lastId;
  const openCount = state.comments.filter((comment) =>
    comment.status === "open"
  ).length;
  return {
    title: state.title,
    content: markdown,
    text: state.content,
    version: state.content.version,

    comments: state.comments,
    openCount,
    replies: state.replies,
    replyCount: state.replies.length,
    selectAnchors: selectAnchors(state),
    addComment: post,
    replyToComment: reply,
    resolveComment: resolve,
    reopenComment: reopen,
    deleteComment: remove,
    setTitle: setTitle(state),
    setContent: setContent(state),
    appendLine: appendLine(state),
    prependLine: prependLine(state),
    replaceText: replaceText(state),
    [UI]: (
      <main style="box-sizing:border-box;height:100%;overflow:auto;max-width:1180px;margin:0 auto;padding:16px;font-family:system-ui;color:#20364a">
        <cf-hstack gap="3" align="center" wrap>
          <h1 style="font-size:18px;margin:0;color:#16675e">Shared note</h1>
          <cf-input
            style="flex:1 1 16rem;min-width:0"
            aria-label="Note title"
            placeholder="Untitled note"
            value={state.title}
            oncf-change={editTitle(state)}
          />
          <cf-input
            aria-label="Display name"
            placeholder="Your name (Guest)"
            value={state.displayName}
            oncf-change={editName(state)}
            style="flex:0 1 12rem;min-width:0"
          />
        </cf-hstack>
        <div style="display:flex;flex-wrap:wrap;gap:20px;align-items:flex-start">
          <section style="flex:2 1 28rem;min-width:0">
            <cf-vstack gap="3">
              <cf-hstack align="center" justify="between">
                <strong>Markdown</strong>
                {state.preview
                  ? (
                    <cf-button variant="outline" onClick={togglePreview(state)}>
                      Hide preview
                    </cf-button>
                  )
                  : (
                    <cf-button variant="outline" onClick={togglePreview(state)}>
                      Preview
                    </cf-button>
                  )}
              </cf-hstack>
              <cf-code-editor
                aria-label="Note content"
                title={state.displayName.trim() || "Guest"}
                placeholder="Write in Markdown…"
                language="text/markdown"
                wordWrap
                $value={state.content}
                profiles={state.profiles.map((profile) => ({
                  displayName: profile.displayName,
                  principal: profile.principal,
                }))}
                highlights={state.comments.filter((comment) =>
                  comment.range !== undefined
                ).map((comment) => ({
                  range: comment.range ?? { from: 0, to: 0 },
                  active: comment.id === focused,
                }))}
                oncf-change={selectText(state)}
              />
              {state.preview && (
                <div style="padding:16px;min-height:8rem;border:1px solid #dbe5e9;border-radius:12px">
                  <strong style="color:#16675e">Preview</strong>
                  {markdown === "" && <p>Nothing to preview yet.</p>}
                  <cf-markdown content={markdown} />
                </div>
              )}
            </cf-vstack>
          </section>
          <aside style="flex:1 1 19rem;min-width:0;padding:16px;border-radius:16px;background-color:#f0f6f5;overflow-wrap:anywhere">
            <div style="display:flex;flex-direction:column;gap:12px">
              <cf-hstack align="center" justify="between">
                <h2 style="font-size:17px;margin:0">Comments</h2>
                <cf-badge>{openCount} open</cf-badge>
              </cf-hstack>
              {state.selectionFrom < state.selectionTo
                ? (
                  <strong>
                    {state.waiting
                      ? "Syncing selection…"
                      : "Comment on selection"}
                  </strong>
                )
                : (
                  <cf-input
                    aria-label="Quote"
                    placeholder="Quote from the note (optional)"
                    value={state.quote}
                    oncf-input={editQuote(state)}
                  />
                )}
              <cf-textarea
                aria-label="Comment"
                placeholder="Add a comment…"
                rows={3}
                value={state.commentDraft}
                oncf-input={editComment(state)}
              />
              <cf-hstack justify="end">
                <cf-button
                  color="primary"
                  disabled={state.waiting || state.commentDraft.trim() === ""}
                  onClick={() =>
                    post({ body: state.commentDraft, quote: state.quote })}
                >
                  Post comment
                </cf-button>
              </cf-hstack>
              {state.comments.map((comment) => (
                <article style="padding:14px;border-radius:12px;background-color:white;box-shadow:0 2px 6px #dde8e6">
                  <div style="display:flex;flex-direction:column;gap:8px">
                    <div style="display:flex;align-items:center;justify-content:space-between;flex-wrap:wrap">
                      <span>
                        <cf-author
                          role="note"
                          aria-label="Comment posted by"
                          $value={comment.posted ?? false}
                        />{" "}
                        <small
                          role="note"
                          aria-label="Nickname"
                          style="display:inline-block"
                        >
                          Nickname: {comment.authorName}
                        </small>
                      </span>
                      <span
                        data-pending-output={`thread ${comment.id}`}
                        aria-live="polite"
                        style="font-size:14px;color:#16675e"
                      >
                        {comment.status === "resolved" ? "Resolved" : "Open"}
                      </span>
                    </div>
                    {comment.range !== undefined && (
                      <blockquote>
                        {state.content.slice(
                          comment.range.from,
                          comment.range.to,
                        )}
                      </blockquote>
                    )}
                    {comment.range === undefined && comment.quote !== "" && (
                      <blockquote style="margin:0;border-left:3px solid #54a59b;padding:4px 10px;color:#416461">
                        {comment.quote}
                      </blockquote>
                    )}
                    <div style="white-space:pre-wrap">{comment.body}</div>
                    {comment.id === focused &&
                      state.replies.filter((row) => row.comment.id === focused)
                        .map((row) => (
                          <div style="margin-left:10px;border-left:2px solid #e1ebec;padding-left:12px">
                            <cf-author
                              role="note"
                              aria-label="Reply posted by"
                              $value={row.posted ?? false}
                            />{" "}
                            <small
                              role="note"
                              aria-label="Nickname"
                              style="display:inline-block"
                            >
                              Nickname: {row.authorName}
                            </small>
                            <div style="white-space:pre-wrap">{row.body}</div>
                          </div>
                        ))}
                    <div style="display:flex;gap:4px;align-items:center;flex-wrap:wrap">
                      {comment.id !== focused && (
                        <cf-button
                          size="sm"
                          variant="ghost"
                          onClick={() =>
                            select({ id: comment.id, compose: false })}
                        >
                          Show replies
                        </cf-button>
                      )}
                      {state.replyTarget !== comment.id && (
                        <cf-button
                          size="sm"
                          variant="ghost"
                          onClick={() =>
                            select({ id: comment.id, compose: true })}
                        >
                          Reply
                        </cf-button>
                      )}
                      {comment.status === "open"
                        ? (
                          <button
                            type="button"
                            style={statusButton}
                            data-pending-group={`thread ${comment.id}`}
                            data-pending-text="Resolved"
                            onClick={() => resolve({ id: comment.id })}
                          >
                            Resolve
                          </button>
                        )
                        : (
                          <button
                            type="button"
                            style={statusButton}
                            data-pending-group={`thread ${comment.id}`}
                            data-pending-text="Open"
                            onClick={() => reopen({ id: comment.id })}
                          >
                            Reopen
                          </button>
                        )}
                      {viewer === comment.author && (
                        <cf-button
                          size="sm"
                          color="danger"
                          variant="ghost"
                          onClick={() => remove({ id: comment.id })}
                        >
                          Delete
                        </cf-button>
                      )}
                    </div>
                    {state.replyTarget === comment.id && (
                      <cf-vstack gap="2">
                        <cf-textarea
                          aria-label="Reply"
                          placeholder="Write a reply…"
                          rows={2}
                          value={state.replyDraft}
                          oncf-input={editReply(state)}
                        />
                        <cf-hstack justify="end" gap="2">
                          <cf-button
                            variant="ghost"
                            onClick={() =>
                              select({ id: comment.id, compose: false })}
                          >
                            Cancel
                          </cf-button>
                          <cf-button
                            color="primary"
                            disabled={state.replyDraft.trim() === ""}
                            onClick={() =>
                              reply({ id: comment.id, body: state.replyDraft })}
                          >
                            Post reply
                          </cf-button>
                        </cf-hstack>
                      </cf-vstack>
                    )}
                  </div>
                </article>
              ))}
            </div>
          </aside>
        </div>
      </main>
    ),
  };
});
