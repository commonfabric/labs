import { test } from "@commonfabric/pattern-language/test";

import Main from "./main.tsx";

export const removes = test("still works after the stop is gone", (t) => {
  const carmen = t.owner("Carmen");
  const page = Main({});
  return [
    carmen.sends(page.add, undefined),
    carmen.sends(page.removeStop, undefined),
    carmen.sends(page.removeBoth, undefined),
  ];
});
