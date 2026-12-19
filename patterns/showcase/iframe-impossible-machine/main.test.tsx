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
        newId: "edge:16:sensor-moonlight:12:gate-paradox",
        source: "sensor-moonlight",
        target: "gate-paradox",
      }),
      a.sends(p.wire, {
        newId: "edge:16:sensor-moonlight:12:gate-paradox",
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

/** A reverse edge closes a cycle and must remain addressable for removal. */
export const conflict =
  test("removes a conflicting wire by its canonical identity", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      b.sends(p.wire, {
        newId: "alias",
        source: "gate-paradox",
        target: "sensor-moonlight",
      }).refused("handler"),
      b.sends(p.wire, {
        newId: "edge:12:gate-paradox:16:sensor-moonlight",
        source: "gate-paradox",
        target: "sensor-moonlight",
      }),
      a.sees(
        p.edges,
        (rows) =>
          rows.length === 7 &&
          rows[6].id === "edge:12:gate-paradox:16:sensor-moonlight",
      ),
      a.sends(p.disconnect, ({ read }) => ({ wire: read(p.edges)[6] })),
      b.sees(
        p.edges,
        (rows) => rows.length === 6 && rows[0].source === "sensor-moonlight",
      ),
    ];
  });

/** Invalid settings must never reach the shared evaluator. */
export const settings = test("checks parameters on creation and edit", (t) => {
  const a = t.owner("Ada");
  const p = App({});
  return [
    a.sends(p.start, undefined),
    a.sends(p.append, {
      newId: "bad",
      label: "Delay",
      kind: "delay",
      x: 0,
      y: 0,
      active: false,
      strength: 1,
      operator: "and",
      delaySteps: 0,
      gain: 1,
      offset: 0,
      threshold: 0.5,
    }).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[0],
        key: "strength",
        amount: 1.1,
        active: false,
        operator: "and",
      }),
    ).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[2],
        key: "operator",
        amount: 0,
        active: false,
        operator: "bad",
      }),
    ).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[3],
        key: "delaySteps",
        amount: 1.5,
        active: false,
        operator: "and",
      }),
    ).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[3],
        key: "delaySteps",
        amount: 9,
        active: false,
        operator: "and",
      }),
    ).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[4],
        key: "gain",
        amount: -3,
        active: false,
        operator: "and",
      }),
    ).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[4],
        key: "offset",
        amount: 1.1,
        active: false,
        operator: "and",
      }),
    ).refused("handler"),
    a.sends(
      p.parameter,
      ({ read }) => ({
        part: read(p.nodes)[5],
        key: "threshold",
        amount: -0.1,
        active: false,
        operator: "and",
      }),
    ).refused("handler"),
    a.sees(p.nodes, (rows) => rows.length === 6 && rows[3].delaySteps === 2),
  ];
});
