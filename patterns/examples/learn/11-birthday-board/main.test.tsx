/**
 * The clock of a test starts on November 14, 2023, and only `wait` moves it.
 *
 * In a browser, one press on "Add birthday" adds the person and then submits the
 * form, which empties it. A test sends the two events one after the other.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import Birthdays from "./main.tsx";

export const sorts = test("puts the next birthday first", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({
    people: [
      { name: "Noor", month: 1, day: 23, year: 1994 },
      { name: "Ines", month: 11, day: 13, year: 1988 },
      { name: "Priya", month: 11, day: 15 },
    ],
  });
  return [
    ada.sees(page.board, [
      { name: "Priya", countdown: "tomorrow", event: "has a birthday" },
      { name: "Noor", countdown: "in 70 days", event: "turns 30" },
      // Yesterday was her birthday, so the next one is in a leap year.
      { name: "Ines", countdown: "in 365 days", event: "turns 36" },
    ]),
    wait({ days: 1 }),
    ada.sees(page.board, [
      { name: "Priya", countdown: "today" },
      { name: "Noor", countdown: "in 69 days" },
      { name: "Ines", countdown: "in 364 days" },
    ]),
    wait({ days: 1 }),
    ada.sees(page.board, [
      { name: "Noor", countdown: "in 68 days" },
      { name: "Ines", countdown: "in 363 days" },
      { name: "Priya", countdown: "in 365 days" },
    ]),
  ];
});

export const sameDay = test("shows both people of the next day", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({
    people: [
      { name: "Noor", month: 1, day: 23 },
      { name: "Ines", month: 11, day: 15 },
      { name: "Priya", month: 11, day: 15 },
    ],
  });
  return [
    // The page has this button only if it shows Priya beside Ines.
    ada.presses(button("Remove Priya")),
    ada.presses(button("Remove Ines")),
    ada.sees(page.board, [{ name: "Noor" }]),
  ];
});

export const leapDay = test("celebrates February 29 every year", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({
    people: [{ name: "Jonas", month: 2, day: 29, year: 2016 }],
  });
  return [
    ada.sees(page.board, [
      { date: "Thursday, February 29", event: "turns 8" },
    ]),
    wait({ days: 108 }),
    ada.sees(page.board, [
      { date: "Friday, February 28", event: "turns 9" },
    ]),
  ];
});

export const adds = test("adds a birthday and empties the form", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({ people: [] });
  return [
    ada.fills(field("Name"), "Lea"),
    ada.presses(button("Add birthday")).refused("handler"),
    // What was refused stays in the form.
    ada.presses(control("form", "Add a birthday")),
    ada.fills(field("Day of birth"), "2020-03-31"),
    ada.presses(button("Add birthday")),
    ada.presses(control("form", "Add a birthday")),
    // The second of two quick presses finds the form empty.
    ada.presses(button("Add birthday")),
    ada.sees(page.board, [{ name: "Lea", event: "turns 4" }]),
  ];
});

export const removes = test("brings back who was removed last", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({
    people: [
      { name: "Noor", month: 1, day: 23, year: 1994 },
      { name: "Jonas", month: 2, day: 29, year: 2016 },
      { name: "Priya", month: 12, day: 12 },
    ],
  });
  return [
    ada.presses(button("Remove Priya")),
    // The second of two quick presses hits the person who moves up.
    ada.presses(button("Remove Noor")),
    ada.sees(page.board, [{ name: "Jonas" }]),
    ada.presses(button("Undo")),
    ada.lacks(button("Undo")),
    ada.sees(page.board, [
      { name: "Noor", event: "turns 30" },
      { name: "Jonas" },
    ]),
  ];
});

export const yearsEnd = test("counts across the end of a year", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({
    people: [
      { name: "Eve", month: 12, day: 31, year: 2000 },
      { name: "Nils", month: 1, day: 1, year: 2000 },
    ],
  });
  return [
    wait({ days: 47 }),
    ada.sees(page.board, [
      { name: "Eve", countdown: "today", event: "turns 23" },
      { name: "Nils", countdown: "tomorrow", event: "turns 24" },
    ]),
    wait({ days: 1 }),
    ada.sees(page.board, [
      { name: "Nils", countdown: "today", event: "turns 24" },
      { name: "Eve", countdown: "in 365 days", event: "turns 24" },
    ]),
  ];
});

// In Sydney, a baby can be born on November 15 while it is November 14 in UTC.
export const newborn = test("waits a year for a first birthday", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({ people: [] });
  return [
    ada.fills(field("Name"), "Lea"),
    ada.fills(field("Day of birth"), "2023-11-15"),
    // A date field sends this while somebody types over a day.
    ada.fills(field("Day of birth"), ""),
    ada.presses(button("Add birthday")),
    ada.sees(page.board, [{ event: "turns 1", countdown: "in 367 days" }]),
    wait({ days: 1 }),
    ada.sees(page.board, [{ event: "turns 1", countdown: "in 366 days" }]),
  ];
});

export const refuses = test("refuses a day that cannot be right", (t) => {
  const ada = t.owner("Ada");
  const page = Birthdays({ people: [] });
  return [
    ada.fills(field("Name"), "Lea"),
    ada.fills(field("Day of birth"), "2023-11-16"),
    ada.presses(button("Add birthday")).refused("handler"),
    ada.fills(field("Day of birth"), "0094-01-23"),
    ada.presses(button("Add birthday")).refused("handler"),
    ada.sees(page.board, []),
  ];
});
