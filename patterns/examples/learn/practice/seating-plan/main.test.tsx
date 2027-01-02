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

export const chairs = test("takes chairs and tables away", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    ada.presses(button("One chair less: Beside the piano")),
    ada.sees(plan.guests, (g) => g[11].table === 2 && g[11].chair === 7),
    // Omar sat on chair 7 and waits in the tray now.
    ada.presses(button("One chair less: Beside the piano")),
    ada.sees(plan.tables, (all) => all[1].chairs === 6),
    ada.presses(button("Seat Omar")),
    ada.sends(plan.pressChair, { table: 2, chair: 7, guest: 0, held: 12 })
      .refused("handler"),
    ada.sends(
      plan.removeTable,
      ({ read }) => ({ table: read(plan.tables)[1] }),
    ).refused("handler"),
    ada.sends(plan.addTable, { name: " On the terrace " }),
    ada.sees(plan.tables, (all) => all[3].number === 4),
    ada.presses(button("One chair more: On the terrace")),
    ada.sees(plan.tables, (all) => all[3].chairs === 9),
    ada.presses(button("Take away: On the terrace")),
    ada.sees(plan.tables, (all) => all.length === 3),
  ];
});

export const apart = test("warns about a pair around the circle", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    ada.lacks(button("They get along: Aunt Hilde and Uncle Bert")),
    ada.sends(plan.pressChair, { table: 1, chair: 3, guest: 3, held: 0 }),
    ada.presses(button("They get along: Aunt Hilde and Uncle Bert")),
    ada.lacks(button("Let go")),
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

export const cancels = test("a guest who cannot come leaves the plan", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const plan = SeatingPlan({});
  return [
    ada.sends(plan.pressChair, { table: 1, chair: 3, guest: 3, held: 0 }),
    // A guest with a chair first has to leave it, so one press loses nobody.
    ada.lacks(button("Cannot come")),
    ada.presses(button("Off the table")),
    ada.fills(field("Name on the card"), " Hilde "),
    ben.presses(button("Seat Hilde")),
    ada.presses(button("Cannot come")),
    ada.sees(plan.summary, "15 of 19 guests have a chair."),
    // The pair with Uncle Bert is gone too.
    ada.sees(plan.apart, (pairs) => pairs.length === 1),
    // Ben still holds the card.
    ben.sends(plan.pressChair, { table: 1, chair: 3, guest: 0, held: 3 })
      .refused("handler"),
    ada.presses(button("Seat Gustav")),
    ada.presses(button("Cannot come")),
    ada.sends(plan.invite, { names: "Gustava" }),
    // A new guest never gets the number of an old card.
    ada.sees(plan.guests, (g) => g[18].card === 21),
  ];
});

export const invites = test("invites several guests at once", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const plan = SeatingPlan({ guests: [], apart: [], nextCard: 1 });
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

export const strange = test("takes only chairs that a table has", (t) => {
  const ada = t.owner("Ada");
  const plan = SeatingPlan({});
  return [
    ada.sends(plan.pressChair, { table: 1, chair: 6.5, guest: 0, held: 19 })
      .refused("handler"),
    ada.sends(plan.pressChair, { table: 1, chair: 0, guest: 0, held: 19 })
      .refused("handler"),
    ada.sends(
      plan.changeChairs,
      ({ read }) => ({ table: read(plan.tables)[1], by: 0 }),
    ),
    ada.sees(plan.tables, (tables) => tables[1].chairs === 8),
  ];
});
