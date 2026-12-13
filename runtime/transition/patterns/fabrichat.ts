/** Shares messages in a social space. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Message {
  name: string;
  text: string;
}
interface Chat {
  messages: Default<Message[], []>;
}

const submit = handler<Message, Chat>(({ name, text }, state) => {
  if (text.trim() === "") throw new Error("Enter a message.");
  state.messages.push({ name, text });
});

/** Publishes each message with the sender's chosen display name. */
export const FabriChat = pattern((s: PatternState<Chat>) => ({
  messages: s.messages.map((row) => ({ name: row.name, text: row.text })),
  submit: submit(s),
}));
