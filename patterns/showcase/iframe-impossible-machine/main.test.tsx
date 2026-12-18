/** Exercises the projections and gestures of Collaborative Impossible Machine. */

import { test } from "@commonfabric/pattern-language/test";

import App from "./main.tsx";

/** Two editors share a scene while each controls their own view. */
export const scene =
  test("Collaborative Impossible Machine synchronizes edits across principals", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      b.sends(p.start, undefined),
      r.sends(p.start, undefined).refused("policy"),
      a.sees(p.nodes, (nodes) => nodes.length === 6),
      a.sends(
        p.move,
        ({ read }) => ({ part: read(p.nodes)[0], x: 100, y: 20 }),
      ),
      b.sees(p.nodes, (nodes) => nodes[0].x === 100),
      b.sends(p.disconnect, ({ read }) => ({ wire: read(p.edges)[0] })),
      a.sees(p.edges, (edges) => edges.length === 5),
      b.sends(p.step, { tick: 4 }),
      a.sees(p.tick, 3),

      b.sends(
        p.parameter,
        ({ read }) => ({
          part: read(p.nodes)[0],
          key: "strength",
          amount: 0.5,
          active: false,
          operator: "and",
        }),
      ),
      a.sees(p.nodes, (rows) => rows[0].strength === 0.5),
      b.sends(p.wire, {
        newId: "link",
        source: "sensor-moonlight",
        target: "gate-paradox",
      }),
      a.sends(p.wire, {
        newId: "duplicate",
        source: "sensor-moonlight",
        target: "gate-paradox",
      }).refused("handler"),
      a.sends(p.append, {
        newId: "bell",
        label: "Bell",
        kind: "actuator",
        x: 1,
        y: 2,
        active: false,
        strength: 1,
        operator: "and",
        delaySteps: 2,
        gain: 1,
        offset: 0,
        threshold: 0.6,
      }),
      b.sees(p.nodes, (rows) => rows.length === 7),
      a.sends(p.select, { id: "bell" }),
      b.sees(p.selected, ""),
      b.sends(p.show, { signals: false }),
      a.sees(p.signals, true),
    ];
  });
