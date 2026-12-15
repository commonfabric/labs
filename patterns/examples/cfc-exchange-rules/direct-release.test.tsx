/** Readers see the default and a separate instance's custom message. */

import { test } from "@commonfabric/pattern-language/test";
import Release from "./direct-release.tsx";

export const messages =
  test("direct-release grants the space reader both messages", (t) => {
    const owner = t.owner("Alice");
    const reader = t.reader("Bob");
    const initial = Release({});
    const custom = Release({ message: "Review-ready summary" });
    return [
      reader.sees(initial.message, "Private until reader evidence is present"),
      reader.sees(custom.message, "Review-ready summary"),
      owner.sees(custom.message, "Review-ready summary"),
    ];
  });
