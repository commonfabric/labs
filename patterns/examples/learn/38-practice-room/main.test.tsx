/** Practices as two people. The test sends what the frame would send. */

import {
  button,
  control,
  field,
  including,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import { Full } from "./full.fixture.tsx";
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
    // A browser submits the form with the same press, and that empties it.
    ada.presses(control("form", "Practice")),
    ada.presses(button("Save practice")),
    ben.sees(room.log, [{ minutes: 2, tempo: 76, note: "Left hand alone" }]),
    ada.sees(room.minutes, ""),
    // Ben has not practiced, so the metronome stays at the start for him.
    ben.sees(room.tempo, 72),
    // A slower practice does not take back what Ada has reached.
    ada.sends(room.setTempo, { tempo: 60 }),
    ada.fills(field("Minutes"), "5"),
    ada.presses(button("Save practice")),
    ada.presses(button("Minuet in G, Petzold, 76 of 116")),
    ada.sees(room.tempo, 76),
  ];
});

export const unsaved = test("keeps what is typed with its piece", (t) => {
  const ada = t.owner("Ada");
  const room = PracticeRoom({});
  return [
    ada.sends(room.join, { name: "Ada" }),
    ada.sends(room.stopped, { seconds: 600 }),
    ada.fills(field("Note"), "Left hand alone"),
    ada.presses(button("Prelude in C, Bach, 48 of 69")),
    ada.sees(room.minutes, ""),
    ada.sees(field("Note").value, ""),
    ada.sees(
      control("status", "Not saved yet").textContent,
      "What you wrote for Minuet in G, Petzold is not saved yet.",
    ),
    // The form is empty, so this saves nothing.
    ada.presses(button("Save practice")),
    ada.presses(control("form", "Practice")),
    ada.presses(button("Minuet in G, Petzold, 72 of 116")),
    ada.sees(room.minutes, "10"),
    ada.sees(field("Note").value, "Left hand alone"),
    ada.presses(button("Save practice")),
    ada.presses(control("form", "Practice")),
    ada.sees(room.log, [
      { piece: { title: "Minuet in G, Petzold" }, minutes: 10 },
    ]),
    ada.presses(button("Prelude in C, Bach, 48 of 69")),
    ada.fills(field("Minutes"), "5"),
    ada.presses(button("Save practice")),
    ada.sees(room.log, [
      { piece: { title: "Minuet in G, Petzold" }, minutes: 10 },
      { piece: { title: "Prelude in C, Bach" }, minutes: 5, note: "" },
    ]),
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

export const years = test("names the year of an old entry", (t) => {
  const ada = t.owner("Ada");
  const room = PracticeRoom({});
  return [
    ada.sends(room.join, { name: "Ada" }),
    ada.fills(field("Minutes"), "20"),
    ada.presses(button("Save practice")),
    wait({ days: 40 }),
    ada.sees(
      control("div", "", room).all.textContent,
      including(["Nov 14, 20 min at 72"]),
    ),
    wait({ days: 40 }),
    ada.sees(
      control("div", "", room).all.textContent,
      including(["Nov 14, 2023, 20 min at 72"]),
    ),
  ];
});

export const checks = test("refuses what is no practice", (t) => {
  const ada = t.owner("Ada");
  const room = PracticeRoom({});
  return [
    // Ada has not joined, so the log could not say who practiced.
    ada.sends(room.save, ({ read }) => ({
      piece: read(room.pieces)[0],
      tempo: 72,
      minutes: "10",
      note: "",
    })).refused("handler"),
    ada.sends(room.join, { name: "Ada" }),
    ada.fills(field("Minutes"), "0"),
    ada.presses(button("Save practice")).refused("handler"),
    // What was refused stays in the form.
    ada.presses(control("form", "Practice")),
    ada.sees(room.minutes, "0"),
    ada.sends(room.stopped, { seconds: -5 }).refused("handler"),
    ada.sends(room.setTempo, { tempo: 900 }),
    ada.sees(room.tempo, 240),
    ada.sends(room.slide, { value: "fast" }).refused("handler"),
    ada.sees(room.tempo, 240),
    ada.sends(room.save, ({ read }) => ({
      piece: read(room.pieces)[0],
      tempo: -5,
      minutes: "10",
    })),
    ada.sees(room.log, [{ minutes: 10, tempo: 30 }]),
  ];
});

export const newPiece = test("adds a piece at the present tempo", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const room = PracticeRoom({});
  return [
    ada.presses(button("Add a piece")),
    ada.fills(field("Title"), "Ode to Joy, Beethoven"),
    ada.fills(field("Goal"), "120"),
    ada.presses(button("Add")),
    ada.presses(control("form", "New piece")),
    ada.presses(button("Ode to Joy, Beethoven, 72 of 120")),
    ada.sees(room.beats, 4),
    ada.sees(room.pieces, (pieces) => pieces.length === 4),

    ada.presses(button("Add a piece")),
    ada.fills(field("Title"), "Clair de lune, Debussy"),
    ada.fills(field("Goal"), "60"),
    ada.sends(room.pickBeats, { value: "many" }),
    ada.sends(room.addPiece, { start: 72 }).refused("handler"),
    ada.sends(room.pickBeats, { value: "3" }),
    // A start that the metronome cannot play
    ada.sends(room.addPiece, { start: -5 }),
    ada.sees(
      room.pieces,
      (pieces) => pieces[4].beats === 3 && pieces[4].start === 30,
    ),
    cleo.lacks(button("Add a piece")),
  ];
});

export const quick = test("counts each of two quick presses", (t) => {
  const ada = t.owner("Ada");
  const room = PracticeRoom({});
  return [
    // The second press comes before the page shows the result of the first.
    ada.sends(room.step, { from: 72, by: 4 }),
    ada.sends(room.step, { from: 72, by: 4 }),
    ada.sees(room.tempo, 80),
    ada.sends(room.step, { from: 80, by: -400 }),
    ada.sees(room.tempo, 30),
  ];
});

export const full = test("takes 6,000 entries and no more", (t) => {
  const ada = t.owner("Ada");
  const room = Full({});
  return [
    ada.sends(room.join, { name: "Ada" }),
    ada.sends(room.fill, { count: 1000 }),
    ada.sends(room.fill, { count: 1000 }),
    ada.sends(room.fill, { count: 1000 }),
    ada.sends(room.fill, { count: 1000 }),
    ada.sends(room.fill, { count: 1000 }),
    ada.sends(room.fill, { count: 999 }),
    ada.sends(room.save, ({ read }) => ({
      piece: read(room.pieces)[0],
      tempo: 72,
      minutes: "10",
      note: "",
    })),
    ada.sends(room.save, ({ read }) => ({
      piece: read(room.pieces)[0],
      tempo: 72,
      minutes: "10",
      note: "",
    })).refused("handler"),
    ada.sees(room.count, 6000),
  ];
});
