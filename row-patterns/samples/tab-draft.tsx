import {
  type Default,
  handler,
  pattern,
  type PerSession,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import { submit, template } from "@commonfabric/pattern-language/prototype";

interface State {
  draft: PerSession<Writable<Default<string, "">>>;
  expanded: PerSession<Writable<Default<boolean, false>>>;
}

interface TextEvent {
  text: string;
}

interface Visible {
  text: string;
  expanded: boolean;
}

interface Verbs {
  saveDraft: Verb<TextEvent>;
  togglePreview: Verb<{ expanded: boolean }>;
}

const saveDraft = handler<TextEvent, Pick<State, "draft">>(
  (event, { draft }) => {
    draft.set(event.text);
  },
);

const togglePreview = handler<{ expanded: boolean }, Pick<State, "expanded">>(
  (event, { expanded }) => {
    expanded.set(event.expanded);
  },
);

export default pattern<State, Visible & Verbs & { [UI]: unknown }>(
  ({ draft, expanded }) => ({
    text: draft.get(),
    expanded: expanded.get(),
    saveDraft: saveDraft({ draft }),
    togglePreview: togglePreview({ expanded }),
    [UI]: template((view: Visible, verbs: Verbs) => (
      <section aria-label="Tab draft">
        <h2>Tab draft</h2>
        <form onSubmit={submit(verbs.saveDraft)}>
          <label>
            Draft<input name="text" type="text" aria-label="Draft" />
          </label>
          <button type="submit">Keep draft</button>
        </form>
        <button
          type="button"
          onClick={() => verbs.togglePreview({ expanded: !view.expanded })}
        >
          Toggle preview
        </button>
        {view.expanded
          ? (
            <p id="draft-preview">
              {view.text === "" ? "Empty draft" : view.text}
            </p>
          )
          : <p>Preview closed</p>}
      </section>
    )),
  }),
);
