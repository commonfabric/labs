import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  scheduleLoopbackTool,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Proposal {
  text: string;
}
interface Write {
  text: string;
  approved: boolean;
}
interface State {
  marks: PerSpace<LocalRelation<Proposal, "writer">>;
}
interface View {
  count: number;
  ask: Verb<Proposal>;
  write: Verb<Write>;
  [UI]: unknown;
}

const ask = handler<Proposal, Record<never, never>>((event) => {
  scheduleLoopbackTool(event.text);
});
const write = handler<Write, State>((event, { marks }, { issuer }) => {
  require(event.approved);
  marks.putKey(compositeKey(issuer, requestId()), { text: event.text });
});

export default pattern<State, View>(({ marks }) => ({
  count: marks.length,
  ask: ask({}),
  write: write({ marks }),
  [UI]: template((view: { count: number }, verbs: { ask: Verb<Proposal> }) => (
    <section>
      <p>{view.count} confirmed</p>
      <form onSubmit={submit(verbs.ask)}>
        <input name="text" aria-label="Prompt" required />
        <button type="submit">Ask</button>
      </form>
    </section>
  )),
}));
