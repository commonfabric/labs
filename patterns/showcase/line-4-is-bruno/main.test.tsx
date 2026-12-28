import { button, test } from "@commonfabric/pattern-language/test";

import Main from "./main.tsx";

// The page and a longer test are more than the compiler accepts in one program.
// `network.test.tsx` tests the handlers.
export const opens = test("opens on a full year", (t) => {
  const carmen = t.owner("Carmen");
  const network = Main({});
  return [
    carmen.sees(network.owner, ""),
    carmen.presses(button("Ice rink, both on the floor, line 4, Jan 3")),
  ];
});
