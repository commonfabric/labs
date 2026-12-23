import { test } from "@commonfabric/pattern-language/test";

import Main from "./documented.tsx";

export const compiles = test("compiles", (t) => {
  const mika = t.owner("Mika");
  const app = Main({});
  return [mika.sees(app.n, 1)];
});
