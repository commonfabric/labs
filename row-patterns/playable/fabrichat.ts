import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRowLink,
  require,
  rowKey,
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

interface Output {
  messages: {
    $key: string;
    issuer: Message["issuer"];
    text: string;
    replyTo: string;
  }[];
  send: Verb<Send>;
  reply: Verb<Reply>;
}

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
}));
