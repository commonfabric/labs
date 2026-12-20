// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Records raw submissions from independent and controlled text editors. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

/** Each submission appends a row, including duplicates and empty strings. */
interface State {
  /** Text received by the action in insertion order. */
  items: PerSpace<Default<{ text: string }[], []>>;

  /** Only the controlled editors share a draft. */
  draft: PerSpace<Default<string, "">>;
}

/** The component event argument exposed to each handler. */
type Edit = { detail: { value: string } };

const add = handler<Edit, Pick<State, "items">>(
  ({ detail }, state) => {
    state.items.push({ text: detail.value });
  },
);

const edit = handler<Edit, Pick<State, "draft">>(
  ({ detail }, state) => {
    state.draft = detail.value;
  },
);

const commit = handler<Edit, State>(
  ({ detail }, state) => {
    state.items.push({ text: detail.value });
    state.draft = "";
  },
);

/** Exposes each committed payload as a separate list item. */
export const Submissions = pattern((state: PatternState<State>) => {
  const addItem = add(state);
  const change = edit(state);
  const send = commit(state);
  return {
    change,
    addItem,
    send,
    [UI]: (
      <section>
        <cf-input oncf-submit={addItem} />
        <cf-textarea oncf-submit={addItem} />
        <cf-input
          value={state.draft}
          oncf-input={change}
          oncf-submit={send}
          timingStrategy="immediate"
        />
        <cf-input
          value={state.draft}
          oncf-input={change}
          oncf-submit={send}
          timingStrategy="debounce"
        />
        <cf-textarea
          value={state.draft}
          oncf-input={change}
          oncf-submit={send}
          timingStrategy="immediate"
        />
        <cf-textarea
          value={state.draft}
          oncf-input={change}
          oncf-submit={send}
          timingStrategy="debounce"
        />
        <ol>{state.items.map((item) => <li>{item.text}</li>)}</ol>
      </section>
    ),
  };
});
