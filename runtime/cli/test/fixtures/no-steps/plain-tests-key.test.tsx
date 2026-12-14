/**
 * Fixture: the pattern returns a step under a plain `tests` key rather than the
 * reserved `[TESTS]`, so the runner finds no steps. The assertion is false, so
 * the file could not pass if the step ran.
 */

import { assert, pattern } from "commonfabric";

export default pattern(() => ({
  tests: [{ assertion: assert(() => false) }],
}));
