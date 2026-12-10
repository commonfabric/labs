import {
  handler,
  pattern,
  type PerSpace,
  type Statement,
  type Verb,
} from "@commonfabric/pattern-language";

interface Message extends Statement {
  text: string;
}

interface Room {
  messages: PerSpace<Message[]>;
}

interface Submit {
  text: string;
}

interface Summary {
  count: number;
  sentByViewer: number;
  send: Verb<Submit>;
}

const submit = handler<Submit, Room>((event, { messages }) => {
  messages.push({ text: event.text });
});

export default pattern<Room, Summary>(({ messages }, { viewer }) => {
  const sentByViewer = messages.filter((message) => message.issuer === viewer);
  return {
    count: messages.length,
    sentByViewer: sentByViewer.length,
    send: submit({ messages }),
  };
});
