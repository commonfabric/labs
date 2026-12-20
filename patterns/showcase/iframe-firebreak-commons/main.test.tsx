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
      b.sends(p.act, { id: "x", turn: 1, type: "water", tileId: "tile-1-2" }),
      a.sends(p.act, { id: "x", turn: 1, type: "water", tileId: "tile-1-2" }),
      a.sends(p.act, { id: "y", turn: 1, type: "advance-turn", tileId: "" }),
      r.sees(p.actions, [{ type: "water" }, { type: "advance-turn" }]),
      r.sends(p.act, { id: "z", turn: 2, type: "water", tileId: "tile-1-2" })
        .refused("policy"),

      a.sends(p.crew, { name: "West", color: "blue", tool: "bogus" }).refused(
        "handler",
      ),
      a.sees(p.tool, "water"),
      a.sees(p.color, "blue"),
    ];
  });

/** The shared log accepts only turns and cells on the simulated board. */
export const bounds = test("rejects invalid turns and tiles", (t) => {
  const a = t.owner("Ada");
  const p = App({});
  return [
    a.sends(p.act, { id: "x", turn: 0, type: "water", tileId: "tile-1-2" })
      .refused("handler"),
    a.sends(p.act, { id: "x", turn: 1.5, type: "water", tileId: "tile-1-2" })
      .refused("handler"),
    a.sends(p.act, { id: "x", turn: 13, type: "advance-turn", tileId: "" })
      .refused("handler"),
    a.sends(p.act, {
      id: "x",
      turn: 1,
      type: "advance-turn",
      tileId: "tile-0-0",
    }).refused("handler"),
    a.sends(p.act, { id: "x", turn: 1, type: "firebreak", tileId: "tile-9-0" })
      .refused("handler"),
    a.sends(p.act, { id: "x", turn: 1, type: "evacuate", tileId: "tile-0-7" })
      .refused("handler"),
    a.sends(p.act, { id: "x", turn: 1, type: "water", tileId: "1,2" }).refused(
      "handler",
    ),
    a.sees(p.actions, []),
    a.sends(p.act, { id: "x", turn: 12, type: "water", tileId: "tile-8-6" }),
    a.sees(p.actions, [{ turn: 12, tileId: "tile-8-6" }]),
  ];
});
