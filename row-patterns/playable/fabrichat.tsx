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
  type LocalRowLink,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Message extends Statement {
  text: string;
  replyTo: LocalRowLink;
  sequence: Integer;
}

interface Room {
  messages: PerSpace<Message[]>;
}

interface Send {
  text: string;
}

interface Reply extends Send {
  rootId: string;
}

interface Visible {
  messages: {
    $key: string;
    issuer: Message["issuer"];
    text: string;
    replyTo: string;
  }[];
}

interface Verbs {
  send: Verb<Send>;
  reply: Verb<Reply>;
}

interface MessageView {
  $key: string;
  author: string;
  shortAuthor: string;
  ownMessage: boolean;
  text: string;
}
interface ThreadView extends MessageView {
  opened: boolean;
  replyLabel: string;
  threadPreview: string;
  replies: MessageView[];
}
interface RoomView {
  room: string;
  hasMessages: boolean;
  messageLabel: string;
  threads: ThreadView[];
  threadPanel: ThreadView[];
}
type RoomActions = Verbs & { toggleReply: Verb<{ row: string }> };

type Output = Visible & Verbs & { [UI]: unknown };
const cleanText = (value: string): string => value.trim();

const send = handler<Send, Room>((event, { messages }) => {
  const text = cleanText(event.text);
  require(text !== "");
  messages.push({
    text: text,
    replyTo: "",
    sequence: messages.reduce((max, row) =>
      Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
  });
});

const reply = handler<Reply, Room>((event, { messages }) => {
  const root = messages.find((row) => rowKey(row) === event.rootId);
  require(root !== undefined);
  require(root.replyTo === "");
  const text = cleanText(event.text);
  require(text !== "");
  messages.push({
    text: text,
    replyTo: event.rootId,
    sequence: messages.reduce((max, row) =>
      Math.max(max, row.sequence), messages[0]?.sequence ?? 0) + 1,
  });
});

export default pattern<Room, Output>(({ messages }) => ({
  messages: messages.toSorted((a, b) =>
    (a.sequence - b.sequence) || compareRowKeys(a, b)
  )
    .map((row) => ({
      $key: rowKey(row),
      issuer: row.issuer,
      text: row.text,
      replyTo: row.replyTo,
    })),
  send: send({ messages }),
  reply: reply({ messages }),
  [UI]: template(
    "fabrichat",
    (view: RoomView, verbs: RoomActions) => (
      <section className="panel chat">
        <div className="chat-room-header">
          <h2>{view.room}</h2>
        </div>
        {view.hasMessages
          ? (
            <div className="messages" aria-label="Conversation">
              {view.threads.map((thread) => (
                <article key={thread.$key} className="message chat-message">
                  <div className="chat-message-row" data-message={thread.$key}>
                    <span
                      className="chat-author-badge"
                      aria-hidden="true"
                      data-own-message={thread.ownMessage}
                    >
                      {thread.shortAuthor}
                    </span>
                    <div>
                      <span className="author">{thread.author}</span>
                      <p className="message-text">{thread.text}</p>
                      <button
                        type="button"
                        className="text-button chat-reply-link"
                        aria-expanded={thread.opened}
                        onClick={() =>
                          verbs.toggleReply({ row: thread.$key })}
                      >
                        {thread.replyLabel}
                      </button>
                    </div>
                  </div>
                </article>
              ))}
            </div>
          )
          : <p className="empty chat-empty">No messages yet. Say hello!</p>}
        <form className="form chat-composer" onSubmit={submit(verbs.send)}>
          <label className="field">
            <span>{view.messageLabel}</span>
            <textarea name="text" data-enter-submit="" maxLength={2000} />
          </label>
          <button type="submit" className="primary">Send message</button>
        </form>
        {view.threadPanel.map((thread) => (
          <section
            key={thread.$key}
            className="thread chat-thread"
            aria-label="Message thread"
          >
            <div className="chat-thread-header">
              <h3>Thread</h3>
              <button
                type="button"
                className="text-button"
                onClick={() => verbs.toggleReply({ row: thread.$key })}
              >
                Close thread
              </button>
            </div>
            <p className="chat-thread-preview">{thread.threadPreview}</p>
            {thread.replies.map((reply) => (
              <article
                key={reply.$key}
                className="chat-message-row chat-reply"
                data-message={reply.$key}
              >
                <span
                  className="chat-author-badge"
                  aria-hidden="true"
                  data-own-message={reply.ownMessage}
                >
                  {reply.shortAuthor}
                </span>
                <div>
                  <span className="author">{reply.author}</span>
                  <p className="message-text">{reply.text}</p>
                </div>
              </article>
            ))}
            <form
              className="form chat-thread-composer"
              onSubmit={submit(verbs.reply, { rootId: thread.$key })}
            >
              <label className="field">
                Your reply<textarea
                  name="text"
                  data-enter-submit=""
                  maxLength={2000}
                  data-draft-key={thread.$key}
                />
              </label>
              <button type="submit" className="primary">Send reply</button>
            </form>
          </section>
        ))}
      </section>
    ),
  ),
}));
