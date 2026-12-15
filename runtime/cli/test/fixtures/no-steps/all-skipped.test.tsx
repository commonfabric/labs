/**
 * Fixture: every step is marked `skip`. The assertion is false, so the file
 * could not pass if the steps ran.
 */

import { action, assert, pattern, TESTS } from "commonfabric";

export default pattern(() => ({
  [TESTS]: [
    { action: action(() => {}), skip: true },
    { assertion: assert(() => false), skip: true },
  ],
}));
