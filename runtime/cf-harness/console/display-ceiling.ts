/**
 * What the console may show its owner (CFC §8.10.6): a value's label has to
 * fit the console's display ceiling before the value reaches a page.
 *
 * The ceiling is the default one a display has when no authored policy covers
 * it, built by the same `defaultDisplayCeiling` the shell builds its own
 * display's from, so the two cannot drift apart. Its audience is the
 * console's owner, the identity the console's fabric session signs as, which
 * is the person viewing it only while the console is served to that one
 * person. The ceiling admits the atoms naming exactly the owner, and the whole
 * family of prompt caveats, as the CFC specification owner ruled for the
 * default display ceiling (SC-54 in `docs/specs/cfc-spec-changes.md`, whose
 * edit to §8.10.6 is pending). The fit is the display fit's own, by clause
 * subsumption (§8.10.3): a clause of alternatives fits when one of them names
 * the owner, as the person's own prompt, released hits, and account data on a
 * browsing run do (`anyOf(User(owner), ...)`). A clause none of whose
 * alternatives the ceiling admits does not fit, and neither does a label that
 * could not be read, even as one alternative among others. The fit runs none
 * of the exchange rules that would admit a space the owner reads, so it is
 * never wider than the shell's.
 */

import type { DID } from "@commonfabric/identity";
import {
  defaultDisplayFit,
  type LabelDisplayFit,
} from "@commonfabric/html/worker";

/** Whether a value with a label may be shown on the console. */
export type ConsoleDisplayFit = LabelDisplayFit;

/**
 * The fit of a console whose owner it does not know: only a label naming no
 * one, which any display may show.
 */
export const publicConsoleDisplay: ConsoleDisplayFit = defaultDisplayFit();

/** The fit of the console `owner` sees. */
export const ownerConsoleDisplay = (owner: DID): ConsoleDisplayFit =>
  defaultDisplayFit(owner);
