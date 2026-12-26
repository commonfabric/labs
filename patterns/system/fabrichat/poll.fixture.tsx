// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A live poll whose own view shows the effect of a member's pin action. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** State held by the provider, independent of the room. */
interface PollInput {
  /** Whether the poll is pinned. */
  pinned: Default<boolean, false>;
}

const toggle = handler<void, PollInput>((_, s) => {
  s.pinned = !s.pinned;
});

/** Exposes the same action and title to each room that shares this poll. */
export const Poll = pattern((s: PatternState<PollInput>) => ({
  title: s.pinned ? "Poll · Pinned" : "Best day?",
  pinned: s.pinned,
  toggle: toggle(s),
  [UI]: <span>{s.pinned ? "Poll · Pinned" : "Saturday or Sunday"}</span>,
}));
