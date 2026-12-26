// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type TrustedActionWrite,
  UI,
} from "@commonfabric/pattern-language";

/** A draft of one session, for a place that everyone in the space can change. */
interface State {
  place: Default<string, "">;
  message: PerSession<Default<string, "">>;
  sent: TrustedActionWrite<
    Default<string, "">,
    typeof send,
    "Send",
    "Letter"
  >;
}

const editPlace = handler<{ value: string }, State>(({ value }, s) => {
  s.place = value;
});

const editMessage = handler<{ detail: { value: string } }, State>(
  ({ detail }, s) => {
    s.message = detail.value;
  },
);

const send = handler<void, State>((_, s) => {
  s.sent = `${s.message} / ${s.place}`;
  s.message = "";
});

/**
 * A reviewed button that discloses two fields. The page shows a letter of the
 * draft at once, and a letter of the place when the server has answered.
 */
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <section data-ui-pattern="Letter" data-ui-event-integrity="Letter">
      <input aria-label="Place" value={s.place} onInput={editPlace(s)} />
      <cf-textarea
        aria-label="Message"
        value={s.message}
        oncf-input={editMessage(s)}
      />
      <button
        type="button"
        data-ui-action="Send"
        discloses={[s.place, s.message]}
        onClick={send(s)}
      >
        Send
      </button>
      <p>{s.sent}</p>
    </section>
  ),
}));
