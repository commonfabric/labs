/** Checks that the laundry board offers what the views of it need. */

import { test } from "@commonfabric/pattern-language/test";

import Laundry from "./main.tsx";
import { ZofiaReader } from "./testing/reader.tsx";

export const fitsZofia = test("the board fits Zofia's screen", (t) => {
  const zofia = t.owner("Zofia");
  const board = Laundry({});
  const reader = ZofiaReader({});
  return [
    zofia.sends(reader.connect, { laundry: board }),
    zofia.sees(reader.washes, 28),
    zofia.sees(reader.places, 56),
  ];
});
