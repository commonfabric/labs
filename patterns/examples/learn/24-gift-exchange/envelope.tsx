/**
 * One envelope: who opens it, and the name inside.
 *
 * Each envelope is an instance of its own, because `UserRole` names an input of
 * an instance. In a list on the page, every row would have the same readers.
 */

import {
  type Confidential,
  pattern,
  type PatternState,
  type Principal,
  type UserRole,
} from "@commonfabric/pattern-language";

interface State {
  /** Everybody may know whose envelope this is. */
  giver: Principal;

  /**
   * Whom the giver has drawn. The server delivers this value to the person in
   * `giver` and to nobody else. The label stays on everything that is copied or
   * computed from it.
   */
  receiver: Confidential<Principal, readonly [UserRole<"giver">]>;
}

const Envelope = pattern((s: PatternState<State>) => ({
  giver: s.giver,
  receiver: s.receiver,
}));

export default Envelope;
