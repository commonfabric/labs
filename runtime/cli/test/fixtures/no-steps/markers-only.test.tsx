/** Fixture: `[TESTS]` holds only multi-user markers, which do no work. */

import { pattern, TESTS } from "commonfabric";

export default pattern(() => ({
  [TESTS]: [{ label: "here" }, { await: "here" }],
}));
