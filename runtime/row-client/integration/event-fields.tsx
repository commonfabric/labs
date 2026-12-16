// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * Shows each member's private note in an element whose click handler asks
 * for the element's text, beside fields every member reads.
 */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

/** A string visible only to the member who wrote it. */
type Private = Confidential<
  Default<string, "">,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface State {
  note: PerUser<Private>;
  shared: PerSpace<Default<string, "">>;
  marks: PerSpace<Default<number, 0>>;
}

/** Scalar event carried by a text control. */
type Edit = { detail: { value: string } };

const save = handler<Edit, Pick<State, "note">>(({ detail }, state) => {
  state.note = detail.value;
});

// The browser host never fills a field from an element's text, so this
// handler's event can never be sent.
const copy = handler<{ textContent: string }, Pick<State, "shared">>(
  (event, state) => {
    state.shared = event.textContent;
  },
);

const mark = handler<void, Pick<State, "marks">>((_, state) => {
  state.marks = state.marks + 1;
});

export const Probe = pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <cf-input oncf-submit={save(state)} />
      <cf-card onClick={copy(state)}>{state.note}</cf-card>
      <cf-button onClick={mark(state)}>Mark</cf-button>
      <span className="shared">{state.shared}</span>
      <span className="marks">{state.marks}</span>
    </section>
  ),
}));

export default Probe;
