// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Keeps inferred results scoped to each viewer. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
} from "@commonfabric/pattern-language";

type State = {
  secret: PerUser<Default<string, "">>;
  note: PerUser<Default<string, "">>;
};

const setSecret = handler<{ value: string }, State>(({ value }, s) => {
  s.secret = value;
});

const setNote = handler<{ value: string }, State>(({ value }, s) => {
  s.note = value;
});

export default pattern((s: PatternState<State>) => ({
  passThrough: s.secret,
  shout: s.secret.toUpperCase(),
  tagged: { who: s.secret, n: 1 },
  coalesced: s.secret ?? "none",
  holder: { note: s.note },
  setSecret: setSecret(s),
  setNote: setNote(s),
}));
