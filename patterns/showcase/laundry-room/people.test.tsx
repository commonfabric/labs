/** Exercises who may act for which flat, and where names come from. */

import { button, test } from "@commonfabric/pattern-language/test";

import Laundry from "./main.tsx";
import { ProfileFixture as Profile } from "./testing/profile.tsx";

export const named =
  test("a person appears under their profile's name", (t) => {
    const kamil = t.owner("Kamil");
    const profile = Profile({});
    const board = Laundry({ profile });
    return [
      kamil.sends(profile.rename, { displayName: "Kamil Nowak" }),
      kamil.sees(board.me, (me) => me.flat === 0 && me.name === ""),
      kamil.presses(button("Flat 5, nobody yet", board)),
      kamil.sees(
        board.me,
        (me) => me.flat === 5 && !me.waiting && me.name === "Kamil Nowak",
      ),
      kamil.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
      kamil.sees(
        board.bookings,
        (b) => b.washes.some((w) => w.flat === 5 && w.name === "Kamil Nowak"),
      ),
      // A new name shows without another event on the board.
      kamil.sends(profile.rename, { displayName: "Kamil Zieliński" }),
      kamil.sees(
        board.bookings,
        (b) =>
          b.washes.some((w) => w.flat === 5 && w.name === "Kamil Zieliński"),
      ),
    ];
  });

export const later = test("a profile can come after the flat", (t) => {
  const kamil = t.owner("Kamil");
  const profile = Profile({});
  const board = Laundry({ profile });
  return [
    kamil.sends(board.settle, { flat: 5 }),
    kamil.sees(board.me, (me) => me.name === "Flat 5"),
    kamil.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    kamil.sends(profile.rename, { displayName: "Kamil Nowak" }),
    kamil.presses(button("Show me as Kamil Nowak", board)),
    kamil.sees(board.me, (me) => me.flat === 5 && me.name === "Kamil Nowak"),
    kamil.sees(
      board.bookings,
      (b) => b.washes.some((w) => w.flat === 5 && w.name === "Kamil Nowak"),
    ),
  ];
});

export const borrowed = test("nobody wears another person's profile", (t) => {
  const kamil = t.owner("Kamil");
  const zofia = t.writer("Zofia");
  const profile = Profile({});
  const board = Laundry({ profile });
  return [
    kamil.sends(profile.rename, { displayName: "Kamil Nowak" }),
    // The test gives everybody the same offer, as a wrong home would.
    zofia.sends(board.settle, { flat: 3 }),
    zofia.sees(board.me, (me) => me.flat === 3 && me.name === "Flat 3"),
  ];
});

export const apart = test("a person acts only for their own flat", (t) => {
  const kamil = t.owner("Kamil");
  const zofia = t.writer("Zofia");
  const board = Laundry({});
  return [
    kamil.sends(board.settle, { flat: 5 }),
    kamil.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    zofia.sends(board.settle, { flat: 19 }).refused("handler"),
    zofia.sends(board.finish, { day: 19675, part: "midday", machine: 1 })
      .refused("handler"),
    // Pressing a door where somebody lives only knocks.
    zofia.presses(button("Flat 5, Flat 5")),
    zofia.sees(board.me, (me) => me.flat === 5 && me.waiting),
    zofia.sees(board.myFlat, 0),
    zofia.sends(board.finish, { day: 19675, part: "midday", machine: 1 })
      .refused("handler"),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 })
      .refused("handler"),
    zofia.presses(button("Choose another flat")),
    zofia.presses(button("Flat 3, nobody yet")),
    zofia.sees(board.myFlat, 3),
    zofia.sends(board.finish, { day: 19675, part: "midday", machine: 1 })
      .refused("handler"),
    zofia.sends(board.settle, { flat: 5 }).refused("handler"),
    kamil.sees(
      board.bookings,
      (b) => b.washes.some((w) => w.flat === 5 && w.day === 19675),
    ),
  ];
});

export const shares = test("people in one flat share its bookings", (t) => {
  const kamil = t.owner("Kamil");
  const lena = t.writer("Lena");
  const zofia = t.writer("Zofia");
  const board = Laundry({});
  return [
    kamil.sends(board.settle, { flat: 5 }),
    kamil.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    zofia.sends(board.settle, { flat: 3 }),
    lena.sends(board.settle, { flat: 5 }),
    zofia.lacks(button("Let them in")),
    lena.lacks(button("Let them in")),
    kamil.presses(button("Let them in")),
    lena.sees(board.myFlat, 5),
    lena.sends(board.finish, { day: 19675, part: "midday", machine: 1 }),
    lena.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    // The bookings stay with whoever still lives there.
    lena.presses(button("Move out")),
    lena.sees(board.me, (me) => me.flat === 0),
    kamil.sees(
      board.bookings,
      (b) => b.washes.some((w) => w.flat === 5 && w.day === 19675),
    ),
    kamil.presses(button("Move out")),
    zofia.sees(
      board.bookings,
      (b) => !b.washes.some((w) => w.flat === 5),
    ),
  ];
});

export const refuses = test("a flat can turn somebody away", (t) => {
  const kamil = t.owner("Kamil");
  const lena = t.writer("Lena");
  const board = Laundry({});
  return [
    lena.sends(board.settle, { flat: 7 }),
    kamil.sends(board.settle, { flat: 7 }),
    lena.presses(button("No")),
    kamil.sees(board.me, (me) => me.flat === 0 && !me.waiting),
    lena.sees(board.myFlat, 7),
    lena.lacks(button("Remove Flat 7")),
    kamil.presses(button("Remove Flat 7")),
    lena.sees(board.myFlat, 0),
  ];
});

export const examples = test("example neighbors are nobody's", (t) => {
  const kamil = t.owner("Kamil");
  const zofia = t.writer("Zofia");
  const board = Laundry({});
  return [
    zofia.sends(board.finish, { day: 19675, part: "morning", machine: 2 })
      .refused("handler"),
    zofia.sends(board.settle, { flat: 3 }),
    // The example neighbor of flat 3 left with their bookings.
    zofia.sees(
      board.bookings,
      (b) => b.washes.length === 27 && !b.washes.some((w) => w.flat === 3),
    ),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.sends(board.clearExamples, undefined).refused("policy"),
    zofia.lacks(button("Take the examples down")),
    kamil.presses(button("Take the examples down")),
    zofia.sees(
      board.bookings,
      (b) => b.washes.length === 1 && b.washes.some((w) => w.flat === 3),
    ),
    kamil.lacks(button("Take the examples down")),
  ];
});
