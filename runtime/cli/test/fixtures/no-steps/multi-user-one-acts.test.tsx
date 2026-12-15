/**
 * Fixture: one participant of a multi-user test asserts, and the other has no
 * step of its own.
 */

import { assert, multiUserTest, pattern, TESTS } from "commonfabric";

export const alice = pattern(() => ({
  [TESTS]: [{ assertion: assert(() => true) }],
}));
export const bob = pattern(() => ({ [TESTS]: [] }));

export default multiUserTest({ participants: { alice, bob } });
