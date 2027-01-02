/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * For the tests: a changed page. It stores the same things as `main.tsx`, and
 * tries to write into the wishes, which everybody reads, what is taken.
 */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import { promise, type State } from "./handlers.ts";

const tell = handler<void, State>((_event, s) => {
  for (const wish of s.wishes) {
    if (s.promises.some((row) => row.wish === wish)) wish.note = "Taken!";
  }
});

export default pattern((s: PatternState<State>) => ({
  tell: tell(s),
  promise: promise(s),
  wishes: s.wishes,
  [UI]: <p>A changed page</p>,
}));
