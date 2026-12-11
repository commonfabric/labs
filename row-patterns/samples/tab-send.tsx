import {
  type Default,
  handler,
  pattern,
  type PerSession,
  type PerSpace,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Message {
  text: string;
}

interface State {
  messages: PerSpace<LocalRelation<Message, "writer">>;
  draft: PerSession<Writable<Default<string, "">>>;
}

interface Screen {
  text: string;
  sent: (Message & { $key: string })[];
}

interface Actions {
  keepDraft: Verb<Message>;
  sendDraft: Verb<Record<string, never>>;
}

const keepDraft = handler<Message, Pick<State, "draft">>((event, { draft }) => {
  draft.set(event.text);
});

const sendDraft = handler<Record<string, never>, State>(
  (_, { draft, messages }) => {
    require(draft.get() !== "");
    require(draft.get().startsWith("Refuse ") === false);
    require(messages.length < 12);
    messages.putKey(requestId(), { text: draft.get() });
    draft.set("");
  },
);

export default pattern<State, Screen & Actions & { [UI]: unknown }>(
  ({ draft, messages }) => ({
    text: draft.get(),
    sent: messages.toSorted(compareRowKeys).map((row) => ({
      $key: rowKey(row),
      text: row.text,
    })).slice(0, 12),
    keepDraft: keepDraft({ draft }),
    sendDraft: sendDraft({ draft, messages }),
    [UI]: template((view: Screen, verbs: Actions) => (
      <section aria-label="Tab send">
        <h2>Tab send</h2>
        <form onSubmit={submit(verbs.keepDraft)}>
          <label>
            Draft<input name="text" type="text" aria-label="Draft" />
          </label>
          <button type="submit">Keep draft</button>
        </form>
        <p id="kept-draft">{view.text === "" ? "No draft" : view.text}</p>
        <button type="button" onClick={() => verbs.sendDraft({})}>
          Send draft
        </button>
        <ol>
          {view.sent.map((row) => <li key={row.$key}>{row.text}</li>)}
        </ol>
      </section>
    )),
  }),
);
