/** Fixture: one step is marked `skip`, and an action that is not runs. */

import { action, assert, pattern, TESTS } from "commonfabric";

export default pattern(() => ({
  [TESTS]: [
    { action: action(() => {}) },
    { assertion: assert(() => false), skip: true },
  ],
}));
