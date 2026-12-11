import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compositeKey,
  effectText,
  type LocalRelation,
  requestId,
  require,
  scheduleLoopback,
  submit,
  template,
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
  [UI]: unknown;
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
  [UI]: template((view: { count: number }, verbs: { send: Verb<Payload> }) => (
    <section>
      <p>{view.count} submitted</p>
      <form onSubmit={submit(verbs.send)}>
        <label>
          Message<input name="text" required />
        </label>
        <button type="submit">Send</button>
      </form>
      <p aria-label="Loopback response" role="status">
        {effectText(verbs.send)}
      </p>
    </section>
  )),
}));
