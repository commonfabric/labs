/**
 * Plays a leader, Ada, and singers. The clock of a test starts on Tuesday,
 * November 14, 2023, so the first rehearsal of a new page is on November 16.
 *
 * In a browser, one press on "My note", "Save note" and the buttons of the two
 * forms sends the event of the button and then submits the form. A test sends the
 * two one after the other. It cannot press a button in the part `Programme`, so
 * it sends the event of that button.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import Choir from "./main.tsx";

export const keeps = test("a note stays with the person who wrote it", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const choir = Choir({});
  return [
    ada.sends(choir.join, { name: "Ada" }),
    ben.sends(choir.join, { name: "Ben" }),
    cleo.sends(choir.join, { name: "Cleo" }),
    ben.presses(button("My note: Shenandoah")),
    ben.presses(control("form", "Open my note: Shenandoah")),
    ben.fills(field("My note"), "I lose the key in verse 3."),
    ben.presses(button("Save note")),
    ben.presses(control("form", "My note on Shenandoah")),
    ben.lacks(field("My note")),
    ben.sees(choir.notes, [{ song: 4, text: "I lose the key in verse 3." }]),
    // Ada leads, and Cleo sings with Ben. Both find an empty list and an empty
    // field. `cf test` cannot expect that the server refuses a read, so that was
    // tried with `cf read`.
    ada.sees(choir.notes, []),
    cleo.sees(choir.notes, []),
    ada.presses(button("My note: Shenandoah")),
    ada.presses(control("form", "Open my note: Shenandoah")),
    ada.sees(field("My note").value, ""),
    ada.fills(field("My note"), "Slower."),
    ada.presses(button("Save note")),
    ada.sees(choir.notes, [{ song: 4, text: "Slower." }]),
    ben.sees(choir.notes, [{ song: 4, text: "I lose the key in verse 3." }]),
  ];
});

export const changes = test("a note can change and go", (t) => {
  const ada = t.owner("Ada");
  const choir = Choir({});
  return [
    ada.sends(choir.join, { name: "Ada" }),
    ada.presses(button("My note: Shenandoah")),
    ada.presses(control("form", "Open my note: Shenandoah")),
    ada.fills(field("My note"), "Slower."),
    // The second of two quick presses stores no second note.
    ada.presses(button("Save note")),
    ada.presses(button("Save note")),
    ada.presses(control("form", "My note on Shenandoah")),
    ada.sees(choir.notes, [{ song: 4, text: "Slower." }]),
    // The note of another song begins empty, and closing keeps what was there.
    ada.presses(button("My note: The Blue Bird, Stanford")),
    ada.presses(control("form", "Open my note: The Blue Bird, Stanford")),
    ada.sees(field("My note").value, ""),
    ada.fills(field("My note"), "No."),
    ada.presses(button("Close without saving")),
    ada.sees(choir.notes, [{ song: 4, text: "Slower." }]),
    ada.presses(button("My note: Shenandoah")),
    ada.presses(control("form", "Open my note: Shenandoah")),
    ada.sees(field("My note").value, "Slower."),
    ada.fills(field("My note"), " "),
    ada.presses(button("Save note")),
    ada.sees(choir.notes, []),
  ];
});

export const one = test("only one note is open at a time", (t) => {
  const ada = t.owner("Ada");
  const choir = Choir({});
  return [
    ada.sends(choir.join, { name: "Ada" }),
    ada.presses(button("My note: Shenandoah")),
    ada.presses(control("form", "Open my note: Shenandoah")),
    ada.fills(field("My note"), "Slower."),
    // A press on another song would replace what is in the draft.
    ada.lacks(button("My note: The Blue Bird, Stanford")),
    // A song that rests keeps its field until the note is closed.
    ada.presses(button("Let it rest: Shenandoah")),
    ada.sees(field("My note").value, "Slower."),
    ada.presses(button("Save note")),
    ada.presses(control("form", "My note on Shenandoah")),
    ada.lacks(field("My note")),
    ada.sees(button("My note: The Blue Bird, Stanford").count, 1),
  ];
});

export const comes = test("the page counts who comes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const choir = Choir({});
  return [
    // A new page has rehearsals before anybody has done anything.
    ben.sees(choir.rehearsals, [
      {
        when: "Thursday, November 16, 19:30",
        missing: "Soprano, Alto, Tenor, Bass",
      },
      { when: "Thursday, November 23, 19:30" },
      { when: "Thursday, November 30, 18:00", missing: "Soprano, Alto" },
    ]),
    ada.sends(choir.join, { name: "Ada" }),
    ben.sends(choir.join, { name: "Ben" }),
    ada.sees(choir.people, [{ name: "Ada" }, { name: "Ben" }]),
    ada.lacks(button("I come: Thursday, November 16")),
    ada.presses(button("Alto")),
    ben.presses(button("Alto")),
    ada.presses(button("I come: Thursday, November 16")),
    ben.presses(button("I come: Thursday, November 16")),
    // The second of two quick presses counts nothing.
    ben.presses(button("I come: Thursday, November 16")),
    ada.sees(
      choir.rehearsals,
      (r) =>
        r[0].voices === "Soprano 0, Alto 2, Tenor 0, Bass 0" &&
        r[0].missing === "Soprano, Tenor, Bass" &&
        r[1].voices === "Soprano 0, Alto 0, Tenor 0, Bass 0",
    ),
  ];
});

export const own = test("nobody sets the voice or answer of another", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const choir = Choir({});
  return [
    ada.sends(choir.join, { name: "Ada" }),
    ben.sends(choir.join, { name: "Ben" }),
    ada.presses(button("Alto")),
    ada.presses(button("I come: Thursday, November 16")),
    // The events have no field for a person. Ben's change only what is Ben's,
    // and so do those of Ada, who leads.
    ben.sends(choir.chooseVoice, { voice: "Tenor" }),
    ben.sends(choir.answer, ({ read }) => ({
      rehearsal: read(choir.rehearsals)[0].rehearsal,
      coming: false,
    })),
    ben.sees(choir.singers, [{ voice: "Alto" }, { voice: "Tenor" }]),
    ben.sees(
      choir.rehearsals,
      (r) => r[0].voices === "Soprano 0, Alto 1, Tenor 0, Bass 0",
    ),
    ada.sends(choir.chooseVoice, { voice: "Soprano" }),
    ada.sees(choir.singers, [{ voice: "Soprano" }, { voice: "Tenor" }]),
  ];
});

export const refuses = test("nobody answers without a voice", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const kim = t.reader("Kim");
  const choir = Choir({});
  return [
    ben.sends(choir.chooseVoice, { voice: "Bass" }).refused("handler"),
    ben.sends(choir.join, { name: "Ben" }),
    ben.sends(choir.answer, ({ read }) => ({
      rehearsal: read(choir.rehearsals)[0].rehearsal,
      coming: true,
    })).refused("handler"),
    ada.sees(choir.singers, []),
    kim.sends(choir.join, { name: "Kim" }).refused("role"),
    kim.lacks(button("Bass")),
    kim.lacks(button("My note: Shenandoah")),
  ];
});

export const plans = test("only the leader plans", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const choir = Choir({});
  return [
    ada.presses(button("The song has Bass")),
    ada.fills(field("Title"), " Sure on This Shining Night "),
    ada.presses(button("Add the song")),
    ada.presses(control("form", "Add a song")),
    ada.presses(button("Add the song")),
    ada.sees(
      choir.songs,
      (x) =>
        x.length === 5 && x[4].title === "Sure on This Shining Night" &&
        x[4].voices === "SAT",
    ),
    ada.fills(field("Day"), "2023-11-20"),
    ada.fills(field("Place"), "School"),
    ada.presses(button("Plan the rehearsal")),
    ada.presses(control("form", "Plan a rehearsal")),
    ada.presses(button("Plan the rehearsal")),
    ada.sends(choir.plan, ({ read }) => ({
      rehearsal: read(choir.rehearsals)[1].rehearsal,
      song: read(choir.songs)[4],
      on: true,
    })),
    ben.sees(
      choir.rehearsals,
      (r) =>
        r.length === 4 && r[1].when === "Monday, November 20, 19:30" &&
        r[1].missing === "Soprano, Alto, Tenor",
    ),
    ada.fills(field("Day"), "2024-01-15"),
    ada.fills(field("Place"), "School"),
    ada.presses(button("Plan the rehearsal")),
    ada.sees(
      choir.rehearsals,
      (r) => r[4].when === "Monday, January 15, 2024, 19:30",
    ),
    ada.fills(field("Day"), "2023-11-02"),
    ada.fills(field("Place"), "School"),
    ada.presses(button("Plan the rehearsal")).refused("handler"),
    // What was refused stays in the form.
    ada.presses(control("form", "Plan a rehearsal")),
    ada.sees(field("Place").value, "School"),
    ben.lacks(button("Plan the rehearsal")),
    ben.sends(choir.addRehearsal, undefined).refused("role"),
    ben.sends(choir.addSong, undefined).refused("role"),
    ben.sends(choir.plan, ({ read }) => ({
      rehearsal: read(choir.rehearsals)[1].rehearsal,
      song: read(choir.songs)[4],
      on: false,
    })).refused("role"),
    ada.presses(button("Let it rest: Shenandoah")),
    ada.lacks(button("My note: Shenandoah")),
    ada.presses(button("Sing again: Shenandoah")),
    ada.lacks(button("Sing again: Shenandoah")),
  ];
});

export const cancels = test("a cancelled rehearsal takes no answers", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const choir = Choir({});
  return [
    ben.sends(choir.join, { name: "Ben" }),
    ben.presses(button("Bass")),
    ada.presses(button("Yes, cancel it: Thursday, November 16")),
    ben.lacks(button("I come: Thursday, November 16")),
    ben.sends(choir.answer, ({ read }) => ({
      rehearsal: read(choir.rehearsals)[0].rehearsal,
      coming: true,
    })).refused("handler"),
    ben.sends(choir.setCancelled, ({ read }) => ({
      rehearsal: read(choir.rehearsals)[0].rehearsal,
      cancelled: false,
    })).refused("role"),
    ada.presses(button("Yes, hold it: Thursday, November 16")),
    ben.presses(button("I come: Thursday, November 16")),
    ben.sees(
      choir.rehearsals,
      (r) => r[0].voices === "Soprano 0, Alto 0, Tenor 0, Bass 1",
    ),
  ];
});

export const passes = test("an old rehearsal leaves the page", (t) => {
  const ada = t.owner("Ada");
  const choir = Choir({});
  return [
    ada.sends(choir.join, { name: "Ada" }),
    ada.presses(button("Bass")),
    // Nobody has answered yet, so the rehearsals move along.
    wait({ days: 7 }),
    ada.sees(choir.rehearsals, [
      { when: "Thursday, November 23, 19:30" },
      { when: "Thursday, November 30, 19:30" },
      { when: "Thursday, December 7, 18:00" },
    ]),
    ada.presses(button("I come: Thursday, November 23")),
    wait({ days: 7 }),
    ada.sees(choir.rehearsals, [
      { when: "Thursday, November 30, 19:30" },
      { when: "Thursday, December 7, 18:00" },
    ]),
  ];
});

export const hidden = test("the page opens with a private profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const choir = Choir({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(choir.join, {}),
    ada.sends(profile.hide, undefined),
    ada.presses(button("Alto", choir)),
    ada.presses(button("I come: Thursday, November 16", choir)),
    ada.presses(button("My note: Shenandoah", choir)),
    ada.presses(control("form", "Open my note: Shenandoah", choir)),
    ada.fills(field("My note", choir), "Slower."),
    ada.presses(button("Save note", choir)),
    ada.sees(choir.notes, [{ text: "Slower." }]),
    ben.sees(choir.people, [{ name: "Ada" }]),
  ];
});
