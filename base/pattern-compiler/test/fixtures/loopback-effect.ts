import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  scheduleLoopback,
} from "@commonfabric/pattern-language/prototype";

interface Payload {
  text: string;
}

interface State {
  messages: PerSpace<LocalRelation<Payload, "writer">>;
}

interface Output {
  count: number;
  send: Verb<Payload>;
}

const send = handler<Payload, State>((event, { messages }, { issuer }) => {
  const message = event.text.trim();
  require(message !== "");
  messages.putKey(compositeKey(issuer, requestId()), { text: message });
  scheduleLoopback(message);
});

export default pattern<State, Output>(({ messages }) => ({
  count: messages.length,
  send: send({ messages }),
}));
