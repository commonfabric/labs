/**
 * The clock of a test starts on November 14, 2023, at 22:13 UTC. NASA lists the
 * new moon before it for November 13 at 09:27, the full moon after it for
 * November 27 at 09:16, and the next new moon for December 12 at 23:32.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import MoonCalendar from "./main.tsx";

export const tonight = test("counts to the next full moon", (t) => {
  const ada = t.owner("Ada");
  const page = MoonCalendar({});
  return [
    ada.sees(page.moon, "Waxing crescent, 3% lit"),
    ada.sees(page.nextFull, "Monday, November 27, in 13 days"),
    ada.sees(page.nextNew, "Tuesday, December 12, in 28 days"),
    wait({ days: 13 }),
    ada.sees(page.moon, "Full moon, 100% lit"),
    ada.sees(page.nextFull, "Monday, November 27, today"),
    wait({ days: 1 }),
    ada.sees(page.nextFull, "Wednesday, December 27, in 29 days"),
  ];
});

// These are the dates of NASA. On June 29, 2026, the moon is full three minutes
// before midnight.
export const years = test("finds the full moons of 2026 and 2027", (t) => {
  const ada = t.owner("Ada");
  const page = MoonCalendar({});
  return [
    ada.presses(button("Year after")),
    ada.presses(button("Year after")),
    ada.presses(button("Year after")),
    ada.sees(page.year, 2026),
    ada.sees(page.fullMoons, [
      "3",
      "1",
      "3",
      "2",
      "1, 31",
      "29",
      "29",
      "28",
      "26",
      "26",
      "24",
      "24",
    ]),
    ada.presses(button("Year after")),
    ada.sees(page.fullMoons, [
      "22",
      "20",
      "22",
      "20",
      "20",
      "19",
      "18",
      "17",
      "15",
      "15",
      "14",
      "13",
    ]),
  ];
});

export const quick = test("counts two presses that send the same year", (t) => {
  const ada = t.owner("Ada");
  const page = MoonCalendar({});
  return [
    ada.sends(page.turn, { shown: 2023, by: -1 }),
    ada.sends(page.turn, { shown: 2023, by: -1 }),
    ada.sees(page.year, 2021),
  ];
});

export const nights = test("shows the moon of other nights in order", (t) => {
  const ada = t.owner("Ada");
  const page = MoonCalendar({});
  return [
    ada.fills(field("What happens in the night"), " Grandma was born "),
    ada.presses(button("See its moon")).refused("handler"),
    ada.fills(field("Day of the night"), "0048-10-18"),
    ada.presses(button("See its moon")).refused("handler"),
    ada.fills(field("Day of the night"), "1948-10-18"),
    ada.presses(button("See its moon")),
    // A browser submits the form with the same press, and that empties it.
    ada.presses(control("form", "Add a night")),
    ada.sees(page.nights, [
      {
        name: "Grandma was born",
        moon: "Full moon, 100% lit",
        when: "Monday, October 18, 1948",
      },
      { moon: "Waxing crescent, 30% lit", when: "Sunday, July 20, 1969" },
      { name: "Mila was born", moon: "Full moon, 100% lit" },
      {
        name: "Camping by the lake",
        moon: "Waxing gibbous, 99% lit",
        when: "Saturday, July 17, 2027 · in 1341 days",
      },
      { name: "Total eclipse of the moon", moon: "Full moon, 100% lit" },
    ]),
  ];
});

export const undoes = test("brings a removed night back", (t) => {
  const ada = t.owner("Ada");
  const page = MoonCalendar({ nights: [{ name: "Hike", date: "2023-11-15" }] });
  return [
    ada.presses(button("Remove Hike")),
    ada.sees(page.nights, []),
    ada.presses(button("Undo")),
    ada.sees(page.nights, [
      { name: "Hike", when: "Wednesday, November 15, 2023 · tomorrow" },
    ]),
    ada.lacks(button("Undo")),
  ];
});
