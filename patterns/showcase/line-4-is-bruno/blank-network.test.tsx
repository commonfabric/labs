import { button, test } from "@commonfabric/pattern-language/test";

import BlankNetwork from "./blank-network.tsx";

export const empty = test("opens without lines", (t) => {
  const bruno = t.owner("Bruno");
  const network = BlankNetwork({});
  return [
    bruno.sees(network.owner, ""),
    bruno.presses(button("year")),
  ];
});
