/** Exercises the guest's verb and the native reset button across roles. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import GuestCounter from "./main.tsx";

/** Readers see each change and cannot make one through either verb. */
export const shared = test("shares the count with read-only viewers", (t) => {
  const owner = t.owner("Owner");
  const writer = t.writer("Writer");
  const reader = t.reader("Reader");
  const app = GuestCounter({});
  return [
    reader.sees(app.count, 0),
    writer.sends(app.increment, { by: 2 }),
    reader.sees(control("status", "Count").textContent, "2"),
    reader.sends(app.increment, { by: 1 }).refused("policy"),
    reader.sends(app.reset, undefined).refused("policy"),
    reader.sees(app.count, 2),
    owner.presses(button("Reset")),
    reader.sees(app.count, 0),
    owner.sends(app.increment, { by: 1 }),
    reader.sees(app.count, 1),
    writer.presses(button("Reset")),
    reader.sees(app.count, 0),
  ];
});
