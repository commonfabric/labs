/**
 * Seats guests, alone and as two people. A test cannot press inside
 * `RoundTable`, so it sends the events that the chairs send.
 */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import SeatingPlan from "./main.tsx";

export const seats = test("seats a guest from the tray", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const plan = SeatingPlan({});
  return [
    ada.sees(
      plan.summary,
      "16 of 20 guests have a chair. One pair sits too close.",
    ),
    ada.presses(button("Seat Priya")),
    // Ben holds nothing, because each tab has its own card.
    ben.lacks(button("Let go")),
    ada.sends(plan.pressChair, { table: 3, chair: 4, guest: 0, held: 19 }),
    ada.lacks(button("Let go")),
    ben.lacks(button("Seat Priya")),
    ben.sees(plan.guests, (g) => g[18].table === 3 && g[18].chair === 4),
    // The second of two quick presses changes nothing.
    ada.sends(plan.pressChair, { table: 3, chair: 4, guest: 0, held: 19 }),
    ben.sees(plan.guests, (g) => g[18].table === 3 && g[18].chair === 4),
  ];
});

export const swaps = test("two guests change places", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    // Hilde takes the chair of Lena, far away from Bert.
    ada.sends(plan.pressChair, { table: 2, chair: 1, guest: 7, held: 3 }),
    ada.sees(plan.guests, (g) => g[2].table === 2 && g[2].chair === 1),
    ada.sees(plan.guests, (g) => g[6].table === 1 && g[6].chair === 3),
    ada.sees(plan.summary, "16 of 20 guests have a chair."),
    // A guest without a chair sends the other one to the tray.
    ada.sends(plan.pressChair, { table: 2, chair: 1, guest: 3, held: 17 }),
    ada.presses(button("Seat Aunt Hilde")),
  ];
});

export const atOnce = test("two people move the same guest", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const plan = SeatingPlan({});
  return [
    // Both pages showed Gustav in the tray and the two chairs free.
    ada.sends(plan.pressChair, { table: 1, chair: 6, guest: 0, held: 20 }),
    ben.sends(plan.pressChair, { table: 3, chair: 4, guest: 0, held: 20 }),
    // He sits where he was put last, and only there.
    ada.sees(plan.guests, (g) => g[19].table === 3 && g[19].chair === 4),
    ada.sees(
      plan.summary,
      "17 of 20 guests have a chair. One pair sits too close.",
    ),
    // Ada's page still showed this chair free.
    ada.sends(plan.pressChair, { table: 3, chair: 4, guest: 0, held: 19 })
      .refused("handler"),
  ];
});

export const full = test("a full table takes nobody", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    ada.sends(plan.joinTable, { table: 3, held: 17 }),
    ada.sees(plan.guests, (g) => g[16].table === 3 && g[16].chair === 4),
    // Joining again does not take a second chair.
    ada.sends(plan.joinTable, { table: 3, held: 17 }),
    ada.sees(plan.guests, (g) => g[16].chair === 4),
    ada.sends(plan.joinTable, { table: 3, held: 18 }),
    ada.sends(plan.joinTable, { table: 3, held: 19 }).refused("handler"),
    ada.sends(plan.pressChair, { table: 3, chair: 7, guest: 0, held: 19 })
      .refused("handler"),
    ada.sends(
      plan.changeChairs,
      ({ read }) => ({ table: read(plan.tables)[2], by: -1 }),
    ).refused("handler"),
    ada.sends(
      plan.changeChairs,
      ({ read }) => ({ table: read(plan.tables)[2], by: 1 }),
    ),
    ada.sends(plan.joinTable, { table: 3, held: 19 }),
    ada.sees(plan.guests, (g) => g[18].table === 3 && g[18].chair === 7),
  ];
});

export const chairs = test("the others close the gap of a chair", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    // Chair 8 is free and goes first.
    ada.sends(
      plan.changeChairs,
      ({ read }) => ({ table: read(plan.tables)[1], by: -1 }),
    ),
    ada.sees(plan.guests, (g) => g[10].chair === 6 && g[11].chair === 7),
    // Then it is chair 5, and the guests on 6 and 7 move up.
    ada.sends(
      plan.changeChairs,
      ({ read }) => ({ table: read(plan.tables)[1], by: -1 }),
    ),
    ada.sees(plan.tables, (all) => all[1].chairs === 6),
    ada.sees(plan.guests, (g) => g[9].chair === 4 && g[10].chair === 5),
    ada.sees(plan.guests, (g) => g[11].chair === 6),
    ada.sends(
      plan.removeTable,
      ({ read }) => ({ table: read(plan.tables)[1] }),
    ).refused("handler"),
    ada.sends(plan.addTable, { name: " On the terrace " }),
    ada.sees(plan.tables, (all) => all[3].number === 4),
    ada.sends(
      plan.removeTable,
      ({ read }) => ({ table: read(plan.tables)[3] }),
    ),
    ada.sees(plan.tables, (all) => all.length === 3),
  ];
});

export const apart = test("warns about a pair around the circle", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    ada.presses(button("They get along: Aunt Hilde and Uncle Bert")),
    ada.sees(plan.summary, "16 of 20 guests have a chair."),
    // Rosa is on chair 1 and Teodor on chair 8 of 8.
    ada.sends(
      plan.keepApart,
      ({ read }) => ({ guest: read(plan.guests)[5], other: "1" }),
    ),
    ada.sends(
      plan.keepApart,
      ({ read }) => ({ guest: read(plan.guests)[5], other: "6" }),
    ).refused("handler"),
    // The same pair the other way round is no second pair.
    ada.sends(
      plan.keepApart,
      ({ read }) => ({ guest: read(plan.guests)[0], other: "6" }),
    ),
    ada.sees(plan.apart, (pairs) => pairs.length === 2),
    ada.sees(
      plan.summary,
      "16 of 20 guests have a chair. One pair sits too close.",
    ),
    // At a table with one chair more, there is a free chair between them.
    ada.sends(
      plan.changeChairs,
      ({ read }) => ({ table: read(plan.tables)[0], by: 1 }),
    ),
    ada.sees(plan.summary, "16 of 20 guests have a chair."),
  ];
});

export const cancels = test("a guest who cannot come frees the chair", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    ada.sends(
      plan.pressChair,
      { table: 1, chair: 1, guest: 1, held: 0 },
    ),
    ada.presses(button("Cannot come")),
    ada.sees(
      plan.summary,
      "15 of 19 guests have a chair. One pair sits too close.",
    ),
    ada.sends(plan.pressChair, { table: 1, chair: 1, guest: 0, held: 1 })
      .refused("handler"),
    ada.presses(button("Comes after all: Rosa")),
    ada.presses(button("Seat Rosa")),
    ada.fills(field("Name on the card"), " Grandma Rosa "),
    // A second press on the card puts it back into the tray.
    ada.presses(button("Seat Grandma Rosa")),
    ada.lacks(button("Let go")),
  ];
});

export const invites = test("invites several guests at once", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const plan = SeatingPlan({ guests: [], apart: [] });
  return [
    ada.sees(plan.summary, "0 of 0 guests have a chair."),
    ada.fills(field("New guests"), "Rosa, , Anton "),
    ada.presses(field("New guests")),
    ada.sees(plan.guests, [
      { card: 1, name: "Rosa", table: 0 },
      { card: 2, name: "Anton", table: 0 },
    ]),
    ada.sends(plan.invite, { names: " , " }).refused("handler"),
    cleo.sends(plan.invite, { names: "Cleo" }).refused("role"),
    cleo.lacks(button("Arrange the tables")),
    cleo.lacks(control("textbox", "New guests")),
  ];
});
