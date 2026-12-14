/**
 * Fixture: neither participant of a multi-user test returns steps under the
 * reserved `[TESTS]` key.
 */

import { assert, multiUserTest, pattern } from "commonfabric";

export const alice = pattern(() => ({
  tests: [{ assertion: assert(() => false) }],
}));
export const bob = pattern(() => ({
  tests: [{ assertion: assert(() => false) }],
}));

export default multiUserTest({ participants: { alice, bob } });
