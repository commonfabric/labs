/** Readers see the default and a separate instance's custom message. */

import { test } from "@commonfabric/pattern-language/test";
import Release from "./imported-policy.tsx";

export const messages =
  test("imported-policy grants the space reader both messages", (t) => {
    const owner = t.owner("Alice");
    const reader = t.reader("Bob");
    const initial = Release({});
    const custom = Release({ message: "Imported policy message" });
    return [
      reader.sees(initial.message, "Protected by the defining module's rules"),
      reader.sees(custom.message, "Imported policy message"),
      owner.sees(custom.message, "Imported policy message"),
    ];
  });
