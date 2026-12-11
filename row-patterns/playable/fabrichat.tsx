import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import {
  attachmentDirectoryAvailable,
  compareRowKeys,
  compositeKey,
  firstProjectedBoolean,
  groupedChoices,
  hasProjectedKey,
  type Integer,
  type LocalRelation,
  type LocalRowLink,
  principalBadge,
  projectedKeyCount,
  publicTextIndex,
  relatedIsSelected,
  requestId,
  require,
  rowEditing,
  rowKey,
  scopedRows,
  scopeLabel,
  selectedRelatedHasKey,
  selectedRelatedRootKey,
  selectedRelatedRootText,
  submit,
  template,
  textExcerpt,
  viewerCanWrite,
  viewerIs,
  writeText,
} from "@commonfabric/pattern-language/prototype";

interface Message extends Statement {
  text: string;
  replyTo: LocalRowLink;
  sequence: Integer;
}

interface ReplyPlacement {
  alsoToMain: boolean;
}

interface MainReply extends Statement {
  rootId: string;
}

interface ComposerDraft extends Send {
  revision: string;
}

interface Room {
  composerDraft: PerUser<Writable<ComposerDraft | null>>;
  replyPlacement: PerUser<LocalRelation<ReplyPlacement, "self", "self">>;
  mainReplies: PerSpace<LocalRelation<MainReply, "issuer">>;
  messages: PerSpace<LocalRelation<Message, "issuer">>;
  reactions: PerSpace<LocalRelation<ReactionFact, "issuer">>;
  messageEdits: PerSpace<LocalRelation<MessageEdit, "issuer">>;
}

interface EditMessage extends Send {
  messageId: string;
}

interface MessageEdit extends Statement {
  messageId: string;
  editedAt: Integer;
}

interface ReactionInput {
  messageId: string;
  emoji: string;
  present: boolean;
}

interface ReactionFact extends Statement {
  messageId: string;
  emoji: string;
}

interface Send {
  text: string;
}

interface Reply extends Send {
  rootId: string;
}

interface PlacedReply extends Reply, ReplyPlacement {}

interface Visible {
  composerText: string | null;
  composerRevision: string | null;
  replyPlacement: ReplyPlacement[];
  mainReplies: { $key: string }[];
  messages: {
    $key: string;
    issuer: Message["issuer"];
    text: string;
    replyTo: string;
  }[];
  reactions: {
    issuer: ReactionFact["issuer"];
    messageId: string;
    emoji: string;
  }[];
  messageEdits: { messageId: string; editedAt: Integer }[];
}

interface Verbs {
  keepComposer: Verb<Send>;
  sendComposer: Verb<ComposerDraft>;
  sendComposerAttached: Verb<ComposerDraft>;
  setReplyPlacement: Verb<ReplyPlacement>;
  postReply: Verb<PlacedReply>;
  postReplyAttached: Verb<PlacedReply>;
  send: Verb<Send>;
  reply: Verb<Reply>;
  sendAttached: Verb<Send>;
  replyAttached: Verb<Reply>;
  setReaction: Verb<ReactionInput>;
  editMessage: Verb<EditMessage>;
}

type Output = Visible & Verbs & { [UI]: unknown };
const cleanText = (value: string): string => value.trim();

const send = handler<Send, Pick<Room, "messages">>((event, { messages }) => {
  require(cleanText(event.text) !== "");
  messages.push({
    text: event.text,
    replyTo: "",
    sequence: messages.reduce((max, row) =>
      Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
  });
});

const keepComposer = handler<Send, Pick<Room, "composerDraft">>(
  (event, { composerDraft }) => {
    composerDraft.set({ text: event.text, revision: requestId() });
  },
);

const sendComposer = handler<
  ComposerDraft,
  Pick<Room, "messages" | "composerDraft">
>(
  (event, { composerDraft, messages }) => {
    require(cleanText(event.text) !== "");
    const draft = composerDraft.get();
    messages.push({
      text: event.text,
      replyTo: "",
      sequence: messages.reduce((max, row) =>
        Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
    });
    if (
      draft !== null && draft.revision === event.revision &&
      draft.text === event.text
    ) {
      composerDraft.set({ text: "", revision: event.revision });
    }
  },
);

const sendComposerAttached = handler<
  ComposerDraft,
  Pick<Room, "messages" | "composerDraft">
>(
  (event, { composerDraft, messages }) => {
    const draft = composerDraft.get();
    messages.push({
      text: event.text,
      replyTo: "",
      sequence: messages.reduce((max, row) =>
        Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
    });
    if (
      draft !== null && draft.revision === event.revision &&
      draft.text === event.text
    ) {
      composerDraft.set({ text: "", revision: event.revision });
    }
  },
);

const reply = handler<Reply, Pick<Room, "messages">>((event, { messages }) => {
  const root = messages.find((row) => rowKey(row) === event.rootId);
  require(root !== undefined);
  require(root.replyTo === "");
  require(cleanText(event.text) !== "");
  messages.push({
    text: event.text,
    replyTo: event.rootId,
    sequence: messages.reduce((max, row) =>
      Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
  });
});

// The host admits these two verbs only with a validated file bundle.
const sendAttached = handler<Send, Pick<Room, "messages">>(
  (event, { messages }) => {
    messages.push({
      text: event.text,
      replyTo: "",
      sequence: messages.reduce((max, row) =>
        Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
    });
  },
);

const replyAttached = handler<Reply, Pick<Room, "messages">>(
  (event, { messages }) => {
    const root = messages.find((row) => rowKey(row) === event.rootId);
    require(root !== undefined);
    require(root.replyTo === "");
    messages.push({
      text: event.text,
      replyTo: event.rootId,
      sequence: messages.reduce((max, row) =>
        Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
    });
  },
);

const postReply = handler<PlacedReply, Pick<Room, "messages" | "mainReplies">>(
  (event, { messages, mainReplies }, { issuer }) => {
    const root = messages.find((row) => rowKey(row) === event.rootId);
    require(root !== undefined);
    require(root.replyTo === "");
    require(cleanText(event.text) !== "");
    const key = compositeKey(issuer, requestId());
    require(messages.hasKey(key) === false);
    messages.putKey(key, {
      text: event.text,
      replyTo: event.rootId,
      sequence: messages.reduce((max, row) =>
        Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
    });
    mainReplies.putKey(key, { rootId: event.rootId }, event.alsoToMain);
  },
);

const postReplyAttached = handler<
  PlacedReply,
  Pick<Room, "messages" | "mainReplies">
>(
  (event, { messages, mainReplies }, { issuer }) => {
    const root = messages.find((row) => rowKey(row) === event.rootId);
    require(root !== undefined);
    require(root.replyTo === "");
    const key = compositeKey(issuer, requestId());
    require(messages.hasKey(key) === false);
    messages.putKey(key, {
      text: event.text,
      replyTo: event.rootId,
      sequence: messages.reduce((max, row) =>
        Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
    });
    mainReplies.putKey(key, { rootId: event.rootId }, event.alsoToMain);
  },
);

const setReplyPlacement = handler<ReplyPlacement, Pick<Room, "replyPlacement">>(
  (event, { replyPlacement }, { issuer }) => {
    replyPlacement.putKey(issuer, { alsoToMain: event.alsoToMain });
  },
);

const quickEmoji = (emoji: string): boolean =>
  emoji === "👍"
    ? true
    : emoji === "❤️"
    ? true
    : emoji === "😂"
    ? true
    : emoji === "😮"
    ? true
    : emoji === "😢"
    ? true
    : emoji === "🎉";

const setReaction = handler<
  ReactionInput,
  Pick<Room, "messages" | "reactions">
>(
  (event, { messages, reactions }, { issuer }) => {
    require(quickEmoji(event.emoji));
    const message = messages.find((row) => rowKey(row) === event.messageId);
    require(message !== undefined);
    const key = compositeKey(issuer, event.messageId, event.emoji);
    if (event.present) {
      reactions.putKey(key, {
        messageId: event.messageId,
        emoji: event.emoji,
      }, reactions.hasKey(key) === false);
    } else {
      reactions.deleteKey(key);
    }
  },
);

const editMessage = handler<
  EditMessage,
  Pick<Room, "messages" | "messageEdits">
>(
  (event, { messages, messageEdits }, { issuer, time }) => {
    require(messages.field(event.messageId, "issuer") === issuer);
    require(cleanText(event.text) !== "");
    messages.putKey(event.messageId, {
      text: event.text,
      replyTo: messages.field(event.messageId, "replyTo")!,
      sequence: messages.field(event.messageId, "sequence")!,
    });
    messageEdits.putKey(compositeKey(issuer, event.messageId), {
      messageId: event.messageId,
      editedAt: time,
    });
  },
);

export const reactionIndex = publicTextIndex("reactions", "messageId");

export default pattern<Room, Output>((
  {
    messages,
    reactions,
    messageEdits,
    mainReplies,
    replyPlacement,
    composerDraft,
  },
) => ({
  composerText: composerDraft.get()?.text ?? null,
  composerRevision: composerDraft.get()?.revision ?? null,
  keepComposer: keepComposer({ composerDraft }),
  sendComposer: sendComposer({ composerDraft, messages }),
  sendComposerAttached: sendComposerAttached({ composerDraft, messages }),
  messages: messages.toSorted((a, b) =>
    (a.sequence - b.sequence) || compareRowKeys(a, b)
  )
    .map((row) => ({
      $key: rowKey(row),
      issuer: row.issuer,
      text: row.text,
      replyTo: row.replyTo,
    })),
  mainReplies: mainReplies.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
  })),
  replyPlacement: replyPlacement.toSorted(compareRowKeys).map((row) => ({
    alsoToMain: row.alsoToMain,
  })),
  setReplyPlacement: setReplyPlacement({ replyPlacement }),
  postReply: postReply({ messages, mainReplies }),
  postReplyAttached: postReplyAttached({ messages, mainReplies }),
  send: send({ messages }),
  reply: reply({ messages }),
  sendAttached: sendAttached({ messages }),
  replyAttached: replyAttached({ messages }),
  reactions: reactions.toSorted(compareRowKeys).map((row) => ({
    issuer: row.issuer,
    messageId: row.messageId,
    emoji: row.emoji,
  })),
  setReaction: setReaction({ messages, reactions }),
  messageEdits: messageEdits.toSorted(compareRowKeys).map((row) => ({
    messageId: row.messageId,
    editedAt: row.editedAt,
  })),
  editMessage: editMessage({ messages, messageEdits }),
  [UI]: template(
    (view: Visible, verbs: Verbs) => (
      <section className="panel chat" data-related-collection="messages">
        <div className="chat-room-header">
          <h2>{scopeLabel("General", "Private room")}</h2>
        </div>
        {attachmentDirectoryAvailable() && (
          <details className="chat-file-directory" data-row-file-directory="">
            <summary>Files</summary>
            <div data-row-file-list="" />
          </details>
        )}
        {view.messages.some((row) =>
            row.replyTo === ""
              ? true
              : hasProjectedKey(view.mainReplies, "$key", row.$key)
          )
          ? (
            <div className="messages" aria-label="Conversation">
              {scopedRows(view.messages, "view", (row) =>
                row.replyTo === ""
                  ? true
                  : hasProjectedKey(view.mainReplies, "$key", row.$key)).map((
                  thread,
                ) => (
                  <article key={thread.$key} className="message chat-message">
                    <div
                      className="chat-message-row"
                      data-message={thread.$key}
                    >
                      <span
                        className="chat-author-badge"
                        aria-hidden="true"
                        data-own-message={viewerIs(thread.issuer)}
                      >
                        {viewerIs(thread.issuer)
                          ? "Y"
                          : principalBadge(thread.issuer)}
                      </span>
                      <div>
                        <span className="author">
                          {viewerIs(thread.issuer) ? "You" : ""}
                        </span>
                        {rowEditing(thread.$key)
                          ? (
                            <form
                              className="form chat-editor"
                              data-editor-save={thread.$key}
                              onSubmit={submit(verbs.editMessage, {
                                messageId: thread.$key,
                              })}
                            >
                              <label className="field">
                                Edit message body<textarea
                                  name="text"
                                  value={thread.text}
                                  data-draft-key={"edit-" + thread.$key}
                                />
                              </label>
                              <div className="actions">
                                <button type="submit" className="primary">
                                  Save edit
                                </button>
                                <button
                                  type="button"
                                  data-editor-toggle={thread.$key}
                                >
                                  Cancel edit
                                </button>
                              </div>
                            </form>
                          )
                          : (
                            <div>
                              <p className="message-text">{thread.text}</p>
                              {hasProjectedKey(
                                view.messageEdits,
                                "messageId",
                                thread.$key,
                              ) && <span className="meta">Edited</span>}
                              {viewerCanWrite() && viewerIs(thread.issuer) && (
                                <button
                                  type="button"
                                  className="text-button"
                                  data-editor-toggle={thread.$key}
                                >
                                  Edit message
                                </button>
                              )}
                            </div>
                          )}
                        <div
                          className="chat-files"
                          data-row-files={thread.$key}
                          data-row-file-upload={rowEditing(thread.$key)}
                        />
                        <div className="chat-reactions">
                          <details
                            name="room-reaction-picker"
                            data-mount-on-open=""
                            data-writer-only=""
                            className="chat-reaction-picker"
                          >
                            <summary
                              className="text-button"
                              aria-label="Add reaction"
                            >
                              React
                            </summary>
                            <div className="chat-reactions">
                              {groupedChoices(
                                "reactions",
                                "messageId",
                                thread.$key,
                                "emoji",
                                ["👍", "❤️", "😂", "😮", "😢", "🎉"],
                                "available",
                                "view",
                              ).map((reaction) => (
                                <form
                                  key={reaction.$key}
                                  data-close-details-on-reset=""
                                  onSubmit={submit(verbs.setReaction, {
                                    messageId: reaction.group,
                                    emoji: reaction.value,
                                    present: true,
                                  })}
                                >
                                  <button
                                    type="submit"
                                    className="chat-reaction"
                                    aria-label={(reaction.mine
                                      ? "Remove"
                                      : "Add") +
                                      " " +
                                      reaction.value + " reaction" +
                                      (reaction.count
                                        ? ", " + reaction.count +
                                          (reaction.count === 1
                                            ? " reaction"
                                            : " reactions")
                                        : "")}
                                  >
                                    {reaction.count
                                      ? reaction.value + " " + reaction.count
                                      : reaction.value}
                                  </button>
                                </form>
                              ))}
                            </div>
                          </details>
                          {groupedChoices(
                            "reactions",
                            "messageId",
                            thread.$key,
                            "emoji",
                            ["👍", "❤️", "😂", "😮", "😢", "🎉"],
                            "present",
                            "view",
                          ).map((reaction) => (
                            <button
                              key={reaction.$key}
                              type="button"
                              className="chat-reaction"
                              data-readonly="disabled"
                              aria-label={(reaction.mine ? "Remove" : "Add") +
                                " " +
                                reaction.value + " reaction" + (reaction.count
                                  ? ", " + reaction.count +
                                    (reaction.count === 1
                                      ? " reaction"
                                      : " reactions")
                                  : "")}
                              aria-pressed={reaction.mine}
                              onClick={() =>
                                verbs.setReaction({
                                  messageId: reaction.group,
                                  emoji: reaction.value,
                                  present: !reaction.mine,
                                })}
                            >
                              {reaction.count
                                ? reaction.value + " " + reaction.count
                                : reaction.value}
                            </button>
                          ))}
                        </div>
                        <button
                          type="button"
                          className="text-button chat-reply-link"
                          aria-expanded={relatedIsSelected(
                            thread.replyTo ? thread.replyTo : thread.$key,
                          )}
                          data-related-select={thread.replyTo
                            ? thread.replyTo
                            : thread.$key}
                        >
                          {thread.replyTo ? "Open thread" : projectedKeyCount(
                              view.messages,
                              "replyTo",
                              thread.$key,
                            )
                            ? projectedKeyCount(
                              view.messages,
                              "replyTo",
                              thread.$key,
                            ) +
                              (projectedKeyCount(
                                  view.messages,
                                  "replyTo",
                                  thread.$key,
                                ) === 1
                                ? " reply"
                                : " replies")
                            : "Reply"}
                        </button>
                      </div>
                    </div>
                  </article>
                )
                )}
            </div>
          )
          : <p className="empty chat-empty">No messages yet. Say hello!</p>}
        <form
          className="form chat-composer"
          onSubmit={submit(verbs.sendComposer, {
            text: view.composerText ?? "",
            revision: view.composerRevision ?? "",
          })}
        >
          <label className="field">
            <span>{"Message " + scopeLabel("General", "Private room")}</span>
            <textarea
              value={view.composerText ?? ""}
              onInput={writeText(verbs.keepComposer, "text")}
              data-enter-submit=""
            />
          </label>
          <div data-chat-compose-files="" />
          <button type="submit" className="primary">Send message</button>
        </form>
        {selectedRelatedRootKey() && (
          <section
            className="thread chat-thread"
            aria-label="Message thread"
            data-related-panel=""
          >
            <div className="chat-thread-header">
              <h3 data-related-heading="">Thread</h3>
              <button
                type="button"
                className="text-button"
                data-related-close=""
              >
                Close thread
              </button>
            </div>
            <p className="chat-thread-preview">
              {"Replying to: " +
                textExcerpt(selectedRelatedRootText("messages", "text"), 180)}
            </p>
            {scopedRows(
              view.messages,
              "related",
              (row) => row.replyTo === selectedRelatedRootKey(),
            ).map((reply) => (
              <article
                key={reply.$key}
                className="chat-message-row chat-reply"
                data-related-child=""
                data-message={reply.$key}
              >
                <span
                  className="chat-author-badge"
                  aria-hidden="true"
                  data-own-message={viewerIs(reply.issuer)}
                >
                  {viewerIs(reply.issuer) ? "Y" : principalBadge(reply.issuer)}
                </span>
                <div>
                  <span className="author">
                    {viewerIs(reply.issuer) ? "You" : ""}
                  </span>
                  {rowEditing(reply.$key)
                    ? (
                      <form
                        className="form chat-editor"
                        data-editor-save={reply.$key}
                        onSubmit={submit(verbs.editMessage, {
                          messageId: reply.$key,
                        })}
                      >
                        <label className="field">
                          Edit message body<textarea
                            name="text"
                            value={reply.text}
                            data-draft-key={"edit-" + reply.$key}
                          />
                        </label>
                        <div className="actions">
                          <button type="submit" className="primary">
                            Save edit
                          </button>
                          <button
                            type="button"
                            data-editor-toggle={reply.$key}
                          >
                            Cancel edit
                          </button>
                        </div>
                      </form>
                    )
                    : (
                      <div>
                        <p className="message-text">{reply.text}</p>
                        {selectedRelatedHasKey(
                          "messageEdits",
                          "messageId",
                          reply.$key,
                        ) && <span className="meta">Edited</span>}
                        {viewerCanWrite() && viewerIs(reply.issuer) && (
                          <button
                            type="button"
                            className="text-button"
                            data-editor-toggle={reply.$key}
                          >
                            Edit message
                          </button>
                        )}
                      </div>
                    )}
                  <div
                    className="chat-files"
                    data-row-files={reply.$key}
                    data-row-file-upload={rowEditing(reply.$key)}
                  />
                  <div className="chat-reactions">
                    <details
                      name="room-reaction-picker"
                      data-mount-on-open=""
                      data-writer-only=""
                      className="chat-reaction-picker"
                    >
                      <summary
                        className="text-button"
                        aria-label="Add reaction"
                      >
                        React
                      </summary>
                      <div className="chat-reactions">
                        {groupedChoices(
                          "reactions",
                          "messageId",
                          reply.$key,
                          "emoji",
                          ["👍", "❤️", "😂", "😮", "😢", "🎉"],
                          "available",
                          "related",
                        ).map((reaction) => (
                          <form
                            key={reaction.$key}
                            data-close-details-on-reset=""
                            onSubmit={submit(verbs.setReaction, {
                              messageId: reaction.group,
                              emoji: reaction.value,
                              present: true,
                            })}
                          >
                            <button
                              type="submit"
                              className="chat-reaction"
                              aria-label={(reaction.mine ? "Remove" : "Add") +
                                " " +
                                reaction.value + " reaction" + (reaction.count
                                  ? ", " + reaction.count +
                                    (reaction.count === 1
                                      ? " reaction"
                                      : " reactions")
                                  : "")}
                            >
                              {reaction.count
                                ? reaction.value + " " + reaction.count
                                : reaction.value}
                            </button>
                          </form>
                        ))}
                      </div>
                    </details>
                    {groupedChoices(
                      "reactions",
                      "messageId",
                      reply.$key,
                      "emoji",
                      ["👍", "❤️", "😂", "😮", "😢", "🎉"],
                      "present",
                      "related",
                    ).map((reaction) => (
                      <button
                        key={reaction.$key}
                        type="button"
                        className="chat-reaction"
                        data-readonly="disabled"
                        aria-label={(reaction.mine ? "Remove" : "Add") + " " +
                          reaction.value + " reaction" + (reaction.count
                            ? ", " + reaction.count +
                              (reaction.count === 1
                                ? " reaction"
                                : " reactions")
                            : "")}
                        aria-pressed={reaction.mine}
                        onClick={() =>
                          verbs.setReaction({
                            messageId: reaction.group,
                            emoji: reaction.value,
                            present: !reaction.mine,
                          })}
                      >
                        {reaction.count
                          ? reaction.value + " " + reaction.count
                          : reaction.value}
                      </button>
                    ))}
                  </div>
                </div>
              </article>
            ))}
            <cf-checkbox
              checked={firstProjectedBoolean(view.replyPlacement, "alsoToMain")}
              oncf-change={() =>
                verbs.setReplyPlacement({
                  alsoToMain: !firstProjectedBoolean(
                    view.replyPlacement,
                    "alsoToMain",
                  ),
                })}
            >
              Also send to the conversation
            </cf-checkbox>
            <form
              className="form chat-thread-composer"
              onSubmit={submit(verbs.postReply, {
                rootId: selectedRelatedRootKey(),
                alsoToMain: firstProjectedBoolean(
                  view.replyPlacement,
                  "alsoToMain",
                ),
              })}
            >
              <label className="field">
                Your reply<textarea
                  name="text"
                  data-enter-submit=""
                  data-draft-key={selectedRelatedRootKey()}
                  data-related-focus=""
                />
              </label>
              <div data-chat-compose-files="" />
              <button type="submit" className="primary">Send reply</button>
            </form>
          </section>
        )}
      </section>
    ),
  ),
}));
