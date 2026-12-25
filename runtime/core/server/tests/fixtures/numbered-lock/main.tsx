import {
  type AnyOf,
  type Confidential,
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
  type Verb,
} from "@commonfabric/pattern-language";
type User<S> = { type: "https://commonfabric.org/cfc/atom/User"; subject: S };
type Members = readonly [AnyOf<readonly [User<"OWNER">, User<"READER">]>];
type State = {
  note: Confidential<Default<string, "empty">, Members>;
  copy: Confidential<Default<string, "empty">, Members>;
  done: Confidential<Default<boolean, false>, Members>;
};
type Output = {
  send: Verb<{ text: string }>;
  asked: boolean;
  readNote: Confidential<string, Members>;
  readCopy: Confidential<string, Members>;
  isDone: Confidential<boolean, Members>;
  write: Verb<void>;
  take: Verb<void>;
  flip: Verb<void>;
};
const tell = handler<{ text: string }, State>(({ text }, s) => {
  s.copy = text;
});
const write = handler<void, State>((_, s) => {
  s.note = "a constant";
});
const take = handler<void, State>((_, s) => {
  s.copy = s.note;
});
const flip = handler<void, State>((_, s) => {
  s.done = !s.done;
});
export const Notes = pattern<State, Output>((s: PatternState<State>) => {
  const send = tell(s);
  const asked = once(send, { text: "now" });
  return {
    send,
    asked: asked.pending,
    readNote: s.note,
    readCopy: s.copy,
    isDone: s.done,
    write: write(s),
    take: take(s),
    flip: flip(s),
  };
});
