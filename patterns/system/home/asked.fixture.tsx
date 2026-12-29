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

type Card = { title: string; done: Default<boolean, false> };
const answer = handler<void, Card>((_, state) => {
  state.done = true;
});

export const AskedCard = pattern((state: PatternState<Card>) => ({
  title: state.title,
  done: state.done,
  [UI]: <button type="button" onClick={answer(state)}>Decide</button>,
}));
