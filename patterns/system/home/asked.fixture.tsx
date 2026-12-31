// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A question target whose answer changes on another page. */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type Card = {
  title: string;
  done: Default<boolean, false>;
  receipt: Default<string, "">;
};
const answer = handler<void, Card>((_, state) => {
  state.done = true;
});

// A test can pass the identifier to the asker without opening the inbox.
const record = handler<{ id: string }, Card>(({ id }, state) => {
  state.receipt = id;
});

export const AskedCard = pattern((state: PatternState<Card>) => ({
  title: state.title,
  record: record(state),
  receipt: state.receipt,
  done: state.done,
  [UI]: <button type="button" onClick={answer(state)}>Decide</button>,
}));
