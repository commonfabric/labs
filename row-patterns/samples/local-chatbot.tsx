import {
  handler,
  pattern,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  effectDialog,
  require,
  scheduleLoopback,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Message {
  text: string;
}

interface Output {
  send: Verb<Message>;
  clear: Verb<Record<never, never>>;
  [UI]: unknown;
}

const send = handler<Message, Record<never, never>>((event) => {
  require(event.text.trim() !== "");
  scheduleLoopback(event.text);
});

const clear = handler<Record<never, never>, Record<never, never>>(
  (_event) => {},
);

export default pattern<Record<never, never>, Output>(() => ({
  send: send({}),
  clear: clear({}),
  [UI]: template((
    _view: Record<never, never>,
    verbs: Pick<Output, "send" | "clear">,
  ) => (
    <section>
      <h2>Untitled Chat</h2>
      {effectDialog(verbs.send, "text", verbs.clear, { stop: true })}
      <form onSubmit={submit(verbs.send)}>
        <label>
          Ask the local test assistant
          <textarea name="text" required maxLength={4096} />
        </label>
        <button type="submit">Send</button>
      </form>
    </section>
  )),
}));
