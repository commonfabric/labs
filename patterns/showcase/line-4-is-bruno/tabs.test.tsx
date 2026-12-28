import { button, test } from "@commonfabric/pattern-language/test";

import BlankNetwork from "./blank-network.tsx";

export const removes =
  test("keeps the page when another tab removes the open stop", (t) => {
    const carmen = t.owner("Carmen");
    const other = carmen.session("another tab");
    const network = BlankNetwork({
      start: "1 | Choir | teal | 2026 | Carmen\n2026-06-06 | Concert |",
    });
    return [
      carmen.presses(button("Begin with the line you were given")),
      carmen.sees(network.owner, "Carmen"),
      carmen.presses(button("Concert, line 1, Jun 6")),
      other.presses(button("Concert, line 1, Jun 6")),
      other.presses(button("Change")),
      other.presses(button("Remove this stop")),
      carmen.sees(button("Change").count, 0),
      carmen.presses(button("month")),
    ];
  });
