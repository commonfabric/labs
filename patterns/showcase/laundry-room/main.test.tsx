/**
 * Exercises the board as neighbors book, wash, move and finish. The test clock
 * starts on day 19675, a Tuesday.
 */

import { button, test, wait } from "@commonfabric/pattern-language/test";

import Laundry from "./main.tsx";

export const opens = test("opens with a week of bookings", (t) => {
  const kamil = t.owner("Kamil");
  const board = Laundry({});
  return [
    kamil.sees(board.today, 19675),
    kamil.sees(board.room, (room) => room.flats.length === 18),
    kamil.sees(board.bookings, (bookings) => bookings.washes.length === 28),
    kamil.sees(board.calendar, (calendar) => calendar.places.length === 56),
    kamil.sees(
      board.bookings,
      (bookings) =>
        bookings.washes.some((w) =>
          w.name === "Rosa (example)" && w.day === 19675 &&
          w.part === "morning" &&
          w.machine === 2
        ),
    ),
  ];
});

export const books = test("a free place takes one booking", (t) => {
  const kamil = t.owner("Kamil");
  const lena = t.writer("Lena");
  const board = Laundry({});
  return [
    kamil.sends(board.book, { day: 19675, part: "midday", machine: 1 }).refused(
      "handler",
    ),
    kamil.sends(board.settle, { flat: 5 }),
    lena.sends(board.settle, { flat: 7 }),
    kamil.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    lena.sees(
      board.calendar,
      (calendar) =>
        calendar.places.some((p) =>
          p.day === 19675 && p.part === "midday" && p.machine === 1 &&
          p.name === "Flat 5"
        ),
    ),
    lena.sends(board.book, { day: 19675, part: "midday", machine: 1 }).refused(
      "handler",
    ),
    lena.sends(board.book, { day: 19675, part: "morning", machine: 1 })
      .refused("handler"),
    lena.sends(board.book, { day: 19674, part: "midday", machine: 2 })
      .refused("handler"),
    lena.sends(board.book, { day: 19682, part: "midday", machine: 2 })
      .refused("handler"),
    lena.sends(board.book, { day: 19675, part: "midday", machine: 3 })
      .refused("handler"),
    lena.sends(board.book, { day: 19676.5, part: "midday", machine: 2 })
      .refused("handler"),
    // The example neighbors of flats 5 and 7 took their bookings along.
    kamil.sees(board.bookings, (bookings) => bookings.washes.length === 27),
  ];
});

export const finishes = test("finishing frees the machine", (t) => {
  const kamil = t.owner("Kamil");
  const zofia = t.writer("Zofia");
  const board = Laundry({});
  return [
    zofia.sends(board.settle, { flat: 3 }),
    kamil.sends(board.settle, { flat: 5 }),
    // The example neighbor left with their bookings when Zofia moved in.
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.sends(board.repeat, {
      place: { day: 19675, part: "morning", machine: 2 },
      weekly: true,
    }),
    kamil.sends(board.finish, { day: 19675, part: "morning", machine: 2 })
      .refused("handler"),
    zofia.sends(board.load, { machine: 2, inside: true }),
    kamil.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 2 && m.load === 3),
    ),
    zofia.sends(board.finish, { day: 19675, part: "morning", machine: 2 }),
    kamil.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 2 && m.load === 0),
    ),
    kamil.sees(
      board.calendar,
      (calendar) =>
        calendar.places.some((p) =>
          p.day === 19675 && p.part === "morning" && p.machine === 2 &&
          p.flat === 0
        ),
    ),
    kamil.sees(
      board.finished,
      (finished) => finished.washes.some((w) => w.name === "Flat 3"),
    ),
    // The weekly booking returns on the next Tuesday.
    zofia.sees(
      board.bookings,
      (bookings) =>
        bookings.washes.some((w) => w.flat === 3 && w.day === 19682),
    ),
    zofia.sends(board.finish, { day: 19675, part: "morning", machine: 2 })
      .refused("handler"),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    kamil.sees(board.finished, (finished) => finished.washes.length === 0),
  ];
});

export const washes = test("only a booked neighbor fills a machine", (t) => {
  const ines = t.owner("Ines");
  const lena = t.writer("Lena");
  const board = Laundry({});
  return [
    ines.sends(board.settle, { flat: 4 }),
    lena.sends(board.settle, { flat: 7 }),
    // An example neighbor's laundry leaves with them.
    ines.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 1 && m.load === 0),
    ),
    ines.sends(board.book, { day: 19675, part: "morning", machine: 1 }),
    ines.presses(button("Put my wash in")),
    lena.sends(board.load, { machine: 1, inside: true }).refused("handler"),
    lena.sends(board.load, { machine: 1, inside: false }),
    ines.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 1 && m.load === 4),
    ),
    ines.presses(button("Take my wash out")),
    ines.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 1 && m.load === 0),
    ),
    ines.presses(button("Put my wash in")),
    lena.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 1 && m.load === 4),
    ),
    // Ines forgets to take the wash out on the board, and Lena is next.
    lena.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    lena.presses(button("Put my wash in")),
    ines.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 1 && m.load === 7),
    ),
  ];
});

export const moves = test("a booking moves to a free place", (t) => {
  const kamil = t.owner("Kamil");
  const board = Laundry({});
  return [
    kamil.sends(board.settle, { flat: 5 }),
    kamil.sends(board.book, { day: 19676, part: "evening", machine: 1 }),
    kamil.sends(board.repeat, {
      place: { day: 19676, part: "evening", machine: 1 },
      weekly: true,
    }),
    kamil.sends(board.move, {
      from: { day: 19676, part: "evening", machine: 1 },
      to: { day: 19676, part: "morning", machine: 1 },
    }).refused("handler"),
    kamil.sees(
      board.bookings,
      (bookings) =>
        bookings.washes.some((w) => w.flat === 5 && w.part === "evening"),
    ),
    kamil.sends(board.move, {
      from: { day: 19676, part: "evening", machine: 1 },
      to: { day: 19675, part: "midday", machine: 2 },
    }),
    kamil.sees(
      board.bookings,
      (bookings) =>
        bookings.washes.some((w) =>
          w.flat === 5 && w.day === 19675 && w.part === "midday" && !w.weekly
        ),
    ),
    // The weekly booking keeps its place in the following weeks.
    kamil.sees(
      board.bookings,
      (bookings) =>
        bookings.washes.some((w) =>
          w.flat === 5 && w.day === 19683 && w.weekly
        ),
    ),
  ];
});

export const repeats = test("a booking becomes weekly and back", (t) => {
  const lena = t.owner("Lena");
  const board = Laundry({});
  return [
    lena.sends(board.settle, { flat: 7 }),
    lena.sends(board.book, { day: 19675, part: "midday", machine: 1 }),
    lena.sends(board.repeat, {
      place: { day: 19675, part: "midday", machine: 1 },
      weekly: true,
    }),
    // Nobody changes a later week, because the weeks before it would be lost.
    lena.sends(board.repeat, {
      place: { day: 19689, part: "midday", machine: 1 },
      weekly: true,
    }).refused("handler"),
    lena.sends(board.finish, { day: 19689, part: "midday", machine: 1 })
      .refused("handler"),
    lena.sends(board.move, {
      from: { day: 19689, part: "midday", machine: 1 },
      to: { day: 19676, part: "midday", machine: 2 },
    }).refused("handler"),
    wait({ days: 7 }),
    lena.sees(
      board.bookings,
      (bookings) =>
        bookings.washes.some((w) =>
          w.flat === 7 && w.day === 19682 && w.part === "midday"
        ),
    ),
    lena.sends(board.repeat, {
      place: { day: 19682, part: "midday", machine: 1 },
      weekly: false,
    }),
    wait({ days: 1 }),
    lena.sees(
      board.bookings,
      (bookings) =>
        !bookings.washes.some((w) => w.flat === 7 && w.part === "midday"),
    ),
  ];
});

export const dries = test("the dryer needs no booking", (t) => {
  const kamil = t.owner("Kamil");
  const lena = t.writer("Lena");
  const board = Laundry({});
  return [
    lena.sends(board.settle, { flat: 7 }),
    lena.lacks(button("Add a dryer")),
    lena.sends(board.addDryer, undefined).refused("role"),
    kamil.presses(button("Add a dryer")),
    kamil.sends(board.addDryer, undefined).refused("handler"),
    lena.sees(
      board.room,
      (room) => room.machines.some((m) => m.name === "Dryer" && m.number === 3),
    ),
    // Nobody can book it, so the calendar keeps its 56 places.
    lena.sends(board.book, { day: 19675, part: "midday", machine: 3 })
      .refused("handler"),
    lena.sees(board.calendar, (calendar) => calendar.places.length === 56),
    lena.sends(board.load, { machine: 3, inside: true }),
    kamil.sees(
      board.room,
      (room) => room.machines.some((m) => m.number === 3 && m.load === 7),
    ),
    kamil.sends(board.settle, { flat: 5 }),
    kamil.sends(board.load, { machine: 3, inside: true }).refused("handler"),
    lena.sends(board.load, { machine: 3, inside: false }),
    kamil.sends(board.load, { machine: 3, inside: true }),
  ];
});
