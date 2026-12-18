/** Exercises the projections and gestures of Signal Propagation Atlas. */

import { test } from "@commonfabric/pattern-language/test";

import App from "./main.tsx";

/** Two editors share a scene while each controls their own view. */
export const scene =
  test("Signal Propagation Atlas synchronizes edits across principals", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const tab = a.session("Field");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      b.sends(p.start, undefined),
      r.sends(p.start, undefined).refused("policy"),
      a.sends(p.setTime, { value: 25 }),
      b.sees(p.cursor, 72),
      a.sends(p.bookmark, {
        id: "mark",
        observationId: "obs-aurora-12",
        note: "Revisit",
        time: 2,
      }),
      b.sees(p.bookmarks, []),
      a.sees(p.bookmarks, [{ note: "Revisit" }]),
      b.sends(p.observe, {
        newId: "new",
        label: "North",
        x: 1,
        y: 2,
        observedAt: 18,
        strength: 0.8,
        band: "echo",
      }),
      r.sees(p.observations, (rows) => rows.length === 7),

      a.sends(p.link, {
        newId: "route",
        fromObservationId: "new",
        toObservationId: "obs-aurora-12",
        departedAt: 30,
        duration: 5,
        band: "echo",
      }),
      b.sees(p.routes, (rows) => rows.length === 6),
      a.sends(p.setBand, { value: "echo" }),
      a.sends(p.layer, { layer: "terrain", enabled: false }),
      a.sends(p.pan, { x: 1, y: 2, scale: 2 }),
      a.sends(p.select, { id: "new" }),
      a.sends(p.hypothesize, {
        id: "h",
        title: "Echo",
        narrative: "Repeated pulse",
        time: 3,
      }),
      tab.sees(p.hypotheses, [{ title: "Echo" }]),
      b.sees(p.hypotheses, []),
      tab.sees(p.cursor, 72),
      tab.sees(p.terrain, true),
      tab.sees(p.band, "all"),
      tab.sees(p.scale, 1),
      tab.sees(p.selected, ""),
    ];
  });
