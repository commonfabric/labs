/**
 * Fixture: the only step of a multi-user test that is not a marker is marked
 * `skip`.
 */

import { assert, multiUserTest, pattern, TESTS } from "commonfabric";

export const alice = pattern(() => ({
  [TESTS]: [{ assertion: assert(() => false), skip: true }, { label: "here" }],
}));
export const bob = pattern(() => ({ [TESTS]: [{ await: "here" }] }));

export default multiUserTest({ participants: { alice, bob } });
