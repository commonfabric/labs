/** Requires the same log to remain usable through a toggle. */

import { test } from "@commonfabric/pattern-language/test";

import Holder from "./holder.tsx";

/** An external holder observes and removes the updated log by identity. */
export const identity = test("a retained reference follows completion", (t) => {
  const p = t.owner("Ada");
  const app = Holder({});
  return [
    p.sends(app.add, { name: "Exercise", icon: "🏃" }),
    p.sends(app.toggle, { habitName: "Exercise" }),
    p.sends(app.toggle, { habitName: "Exercise" }),
    p.sees(app.current, [false]),
    p.sends(app.hold, undefined),
    p.sees(app.name, "Exercise"),
    p.sees(app.matches, true),
    p.sees(app.completed, false),
    p.sends(app.toggle, { habitName: "Exercise" }),
    p.sees(app.current, [true]),
    p.sees(app.matches, true),
    p.sees(app.completed, true),
    p.sends(app.remove, undefined),
    p.sees(app.current, []),
  ];
});
