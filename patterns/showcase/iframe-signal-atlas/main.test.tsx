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

/** The two writers can reuse IDs without sharing either private collection. */
export const fieldbooks =
  test("isolates fieldbooks across writers and shares them across sessions", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const tab = b.session("Other");
    const r = t.reader("Reader");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      a.sends(p.bookmark, {
        id: "x",
        observationId: "obs-aurora-12",
        note: "Ada's note",
        time: 1,
      }),
      a.sends(p.hypothesize, {
        id: "h",
        title: "North",
        narrative: "Ada's theory",
        time: 2,
      }),
      b.sees(p.bookmarks, []),
      b.sees(p.hypotheses, []),
      b.sends(p.bookmark, {
        id: "x",
        observationId: "obs-cinder-27",
        note: "Ben's note",
        time: 3,
      }),
      b.sends(p.hypothesize, {
        id: "h",
        title: "South",
        narrative: "Ben's theory",
        time: 4,
      }),
      tab.sees(p.bookmarks, [{ note: "Ben's note" }]),
      tab.sees(p.hypotheses, [{ narrative: "Ben's theory" }]),
      a.sees(p.bookmarks, [{ note: "Ada's note" }]),
      a.sees(p.hypotheses, [{ narrative: "Ada's theory" }]),
      r.sees(p.bookmarks, []),
      r.sees(p.hypotheses, []),
    ];
  });

/** The field and zoom control use the bounds of the rendered map. */
export const bounds =
  test("refuses invalid measurements, zoom and bookmark targets", (t) => {
    const a = t.owner("Ada");
    const p = App({});
    return [
      a.sends(p.observe, {
        newId: "n",
        label: "North",
        x: 121,
        y: 2,
        observedAt: 10,
        strength: 1,
        band: "echo",
      }).refused("handler"),
      a.sends(p.observe, {
        newId: "n",
        label: "North",
        x: 1,
        y: -1,
        observedAt: 10,
        strength: 1,
        band: "echo",
      }).refused("handler"),
      a.sends(p.pan, { x: 1, y: 2, scale: 0.74 }).refused("handler"),
      a.sends(p.pan, { x: 1, y: 2, scale: 5.1 }).refused("handler"),
      a.sends(p.bookmark, {
        id: "x",
        observationId: "n",
        note: "Missing",
        time: 1,
      }).refused("handler"),
      a.sees(p.bookmarks, []),
      a.sees(p.scale, 1),
      a.sees(p.observations, []),
    ];
  });
