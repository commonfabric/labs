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

interface Pair {
  first: string;
  second: string;
}

interface Output {
  messages: Message[];
  sendPair: Verb<Pair>;
}

const sendPair = handler<Pair, Room>((event, { messages }) => {
  messages.push({ text: event.first });
  messages.push({ text: event.second });
});

export default pattern<Room, Output>(({ messages }) => ({
  messages,
  sendPair: sendPair({ messages }),
}));
