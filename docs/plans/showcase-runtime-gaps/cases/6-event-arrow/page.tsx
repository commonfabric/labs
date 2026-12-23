/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Note {
  round: number;
  text: string;
}

interface State {
  round: Default<number, 47>;
  notes: Default<Note[], []>;
}

const add = handler<{ round: number; text: string }, State>((e, s) => {
  s.notes.push({ round: e.round, text: e.text });
});

/** The text comes from the field and the round from the view. */
export default pattern((s: PatternState<State>) => {
  const send = add(s);
  return {
    ok: s.notes.length === 0,
    [UI]: (
      <cf-message-input
        aria-label="Note"
        buttonText="Pin"
        oncf-send={(e: { detail: { message: string } }) =>
          send({ round: s.round, text: e.detail.message })}
      />
    ),
  };
});
