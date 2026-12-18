/** Exercises the projections and gestures of Firebreak Commons. */

import { test } from "@commonfabric/pattern-language/test";

import App from "./main.tsx";

/** Two editors share a scene while each controls their own view. */
export const scene =
  test("Firebreak Commons synchronizes edits across principals", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const p = App({});
    return [
      a.sees(p.actions, []),
      a.sends(p.crew, { name: "West", color: "blue", tool: "water" }),
      b.sees(p.name, "Commons crew"),
      b.sends(p.act, { id: "x", turn: 1, type: "water", tileId: "1,2" }),
      a.sends(p.act, { id: "x", turn: 1, type: "water", tileId: "1,2" }),
      a.sends(p.act, { id: "y", turn: 1, type: "advance-turn", tileId: "" }),
      r.sees(p.actions, [{ type: "water" }, { type: "advance-turn" }]),
      r.sends(p.act, { id: "z", turn: 2, type: "water", tileId: "1,2" })
        .refused("policy"),

      a.sends(p.crew, { name: "West", color: "blue", tool: "bogus" }).refused(
        "handler",
      ),
      a.sees(p.tool, "water"),
      a.sees(p.color, "blue"),
    ];
  });
