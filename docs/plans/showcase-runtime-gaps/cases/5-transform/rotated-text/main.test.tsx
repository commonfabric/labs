import { control, test } from "@commonfabric/pattern-language/test";

import Main from "./main.tsx";

export const opens = test("opens", (t) => {
  const ann = t.owner("Ann");
  const page = Main({});
  return [ann.lacks(control("ul", "", page))];
});
