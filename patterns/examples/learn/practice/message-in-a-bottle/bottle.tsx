/**
 * One bottle with one letter. Each bottle is an instance of its own, because
 * `UserRole` names an input of an instance: here `to`, a single person.
 *
 * Once the cork is in, the letter stays as it is. Its writer can only take it out
 * and write again, and cannot read it here.
 */

import {
  type AnyOf,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type UserRole,
} from "@commonfabric/pattern-language";

export type Me = {
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
};

/** Whoever sends the event, and the person in `to`. */
type Both = readonly [AnyOf<readonly [Me, UserRole<"to">]>];

interface State {
  /** Everybody may read these two. They are written on the tag. */
  from: Principal;
  to: Principal;

  /** The letter has one reader. Even its writer is refused. */
  text: Confidential<Default<string, "">, readonly [UserRole<"to">]>;

  /**
   * Whether the letter is in the bottle. This needs readers as well: the handler
   * sets it together with the text, so it says something about the text.
   */
  corked: Confidential<Default<boolean, false>, Both>;
}

/**
 * The event names the readers of the text too, and the sender has to be one of
 * them. These readers stay with the text as the two people they were on that
 * day. Without them, the letter would open for whoever is in `to` later: an owner
 * could install a version that writes their own name there.
 */
const cork = handler<{ text: Confidential<string, Both> }, State>(
  ({ text }, s, { issuer }) => {
    if (issuer !== s.from) throw new Error("This is not your bottle.");
    if (s.corked) throw new Error("There is a letter in it already.");
    if (text.trim() === "") throw new Error("Write something first.");
    if (text.length > 20000) throw new Error("This does not fit in a bottle.");
    s.text = text.trim();
    s.corked = true;
  },
);

/**
 * Empties the bottle. Removing a bottle from a list is not enough: it would stay
 * in the space, and the person on the tag could still read the letter.
 */
const uncork = handler<void, State>((_, s, { issuer }) => {
  if (issuer !== s.from) throw new Error("This is not your bottle.");
  s.text = "";
  s.corked = false;
});

const Bottle = pattern((s: PatternState<State>) => ({
  from: s.from,
  to: s.to,
  text: s.text,
  corked: s.corked,
  cork: cork(s),
  uncork: uncork(s),
}));

export default Bottle;
