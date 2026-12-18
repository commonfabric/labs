/** Exercises the projections and gestures of Ring Loops. */

import { test } from "@commonfabric/pattern-language/test";

import App from "./main.tsx";

/** Two editors share a scene while each controls their own view. */
export const scene =
  test("Ring Loops synchronizes edits across principals", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const p = App({});
    return [
      a.sends(p.start, undefined),
      b.sends(p.start, undefined),
      r.sends(p.start, undefined).refused("policy"),
      a.sees(p.tempoBpm, 96),
      b.sends(p.setTempo, { bpm: 132 }),
      a.sees(p.tempoBpm, 132),
      a.sends(p.setTempo, { bpm: 12 }).refused("handler"),
      b.sends(p.setVolume, { volume: 0.25 }),
      a.sees(p.volume, 0.7),
      a.sends(p.clearNotes, { ring: "" }),
      r.sees(p.notes, []),
      b.sends(p.addNote, {
        ring: "bass",
        lane: 1,
        step: 5,
        by: "Ben",
        color: "#4dabf7",
      }),
      a.sees(p.notes, [{ agentName: "Ben", step: 5 }]),
      a.sends(p.removeNote, { ring: "bass", step: 5, lane: 1 }),
      b.sees(p.notes, []),

      a.sends(p.mute, { ring: "drums", muted: true }),
      b.sees(p.muted, []),
      a.sees(p.muted, [{ ringId: "drums" }]),
      b.sends(p.setColor, { color: "#4dabf7" }),
      a.sees(p.color, ""),
    ];
  });

/** Batched placement replaces cells and rolls back on invalid coordinates. */
export const chord = test("places a chord and clears just one ring", (t) => {
  const a = t.owner("Ada");
  const p = App({});
  return [
    a.sends(p.start, undefined),
    a.sees(p.notes, (rows) => rows.length === 13),
    a.sends(p.addNotes, {
      agentName: "Band",
      color: "#123456",
      notes: [{ ring: "bells", step: 7, lane: 2 }, {
        ring: "bells",
        step: 3,
        lane: 0,
      }, { ring: "bells", step: 12, lane: 4 }],
    }),
    a.sees(p.notes, (rows) => rows.length === 15),
    a.sends(p.addNotes, {
      agentName: "Band",
      color: "#123456",
      notes: [{ ring: "bells", step: 5, lane: 2 }, {
        ring: "bass",
        step: 60,
        lane: 2,
      }],
    }).refused("handler"),
    a.sends(p.clearNotes, { ring: "drums" }),
    a.sees(p.notes, (rows) => rows.length === 9),
  ];
});
