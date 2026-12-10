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
  text: string;
}
interface ThreadView extends MessageView {
  opened: boolean;
  replyLabel: string;
  replies: MessageView[];
}
interface RoomView {
  room: string;
  hasMessages: boolean;
  messageLabel: string;
  threads: ThreadView[];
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
        <h2>{view.room}</h2>
        {view.hasMessages
          ? (
            <div className="messages">
              {view.threads.map((thread) => (
                <article key={thread.$key} className="message">
                  <div data-message={thread.$key}>
                    <span className="author">{thread.author}</span>
                    <p className="message-text">{thread.text}</p>
                  </div>
                  <button
                    type="button"
                    className="text-button"
                    aria-expanded={thread.opened}
                    onClick={() =>
                      verbs.toggleReply({ row: thread.$key })}
                  >
                    {thread.replyLabel}
                  </button>
                  {thread.opened && (
                    <div className="thread">
                      {thread.replies.map((reply) => (
                        <div key={reply.$key} data-message={reply.$key}>
                          <span className="author">{reply.author}</span>
                          <p className="message-text">{reply.text}</p>
                        </div>
                      ))}
                      <form
                        className="form"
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
                        <button type="submit" className="primary">
                          Send reply
                        </button>
                      </form>
                    </div>
                  )}
                </article>
              ))}
            </div>
          )
          : <p className="empty">Start the conversation.</p>}
        <form className="form" onSubmit={submit(verbs.send)}>
          <label className="field">
            <span>{view.messageLabel}</span>
            <textarea name="text" data-enter-submit="" maxLength={2000} />
          </label>
          <button type="submit" className="primary">Send message</button>
        </form>
      </section>
    ),
  ),
}));
