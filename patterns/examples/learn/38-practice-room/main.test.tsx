/** Practices as two people. The test sends what the frame would send. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import PracticeRoom from "./main.tsx";

export const practices = test("logs a practice for both people", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const room = PracticeRoom({});
  return [
    ada.sends(room.join, { name: "Ada" }),
    ben.sends(room.join, { name: "Ben" }),
    ada.sees(room.tempo, 72),
    ada.presses(button("Faster")),
    ada.sees(control("status", "Tempo").textContent, "76Andante"),
    ada.sends(room.stopped, { seconds: 130 }),
    ada.sees(room.minutes, "2"),
    ada.fills(field("Note"), "Left hand alone"),
    ada.presses(button("Save practice")),
    ben.sees(room.log, [{ minutes: 2, tempo: 76, note: "Left hand alone" }]),
    ada.sees(room.minutes, ""),
    // Ben begins where he left off, and not where Ada is.
    ben.sees(room.tempo, 72),
  ];
});

export const ownEntries = test("lets nobody remove another's entry", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const room = PracticeRoom({});
  return [
    ada.sends(room.join, { name: "Ada" }),
    ada.fills(field("Minutes"), "20"),
    ada.presses(button("Save practice")),
    ben.lacks(button("Remove Minuet in G, Petzold")),
    ben.sends(room.forget, ({ read }) => ({ entry: read(room.log)[0] }))
      .refused("handler"),
    ada.presses(button("Remove Minuet in G, Petzold")),
    ben.sees(room.log, []),
  ];
});

export const checks = test("refuses what is no practice", (t) => {
  const ada = t.owner("Ada");
  const room = PracticeRoom({});
  return [
    ada.sends(room.join, { name: "Ada" }),
    ada.sends(room.save, ({ read }) => ({
      piece: read(room.pieces)[0],
      tempo: 72,
    })).refused("handler"),
    ada.sends(room.stopped, { seconds: -5 }).refused("handler"),
    ada.sends(room.setTempo, { tempo: 900 }),
    ada.sees(room.tempo, 240),
  ];
});

export const newPiece = test("adds a piece at the present tempo", (t) => {
  const ada = t.owner("Ada");
  const room = PracticeRoom({});
  return [
    ada.presses(button("Add a piece")),
    ada.fills(field("Title"), "Ode to Joy, Beethoven"),
    ada.fills(field("Goal"), "120"),
    ada.presses(button("Add")),
    ada.presses(button("Ode to Joy, Beethoven, 72 of 120")),
    ada.sees(room.beats, 4),
    ada.sees(room.pieces, (pieces) => pieces.length === 4),
  ];
});
