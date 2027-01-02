/** The clock of a test starts on November 14, 2023, and only `wait` moves it. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import LentThings from "./main.tsx";

export const lends = test("counts the days from the day of lending", (t) => {
  const ada = t.owner("Ada");
  const page = LentThings({ loans: [] });
  return [
    ada.fills(field("What you lent"), " Long ladder "),
    // In a browser, each press of the button also submits the form.
    ada.presses(button("Make a card")).refused("handler"),
    ada.presses(control("form", "Lend something")),
    ada.fills(field("Who has it"), "Tom"),
    ada.presses(button("Make a card")),
    ada.presses(control("form", "Lend something")),
    ada.sees(page.away, [{ what: "Long ladder", to: "Tom", days: 0 }]),
    // The sentence is empty again, so a second press adds nothing.
    ada.presses(button("Make a card")),
    wait({ days: 3 }),
    ada.sees(page.away, [{ what: "Long ladder", to: "Tom", days: 3 }]),
  ];
});

export const corrects = test("takes another day for a loan", (t) => {
  const ada = t.owner("Ada");
  const page = LentThings({
    loans: [
      { what: "Drill", to: "Marek", since: "2023-11-01", back: false },
      { what: "Tent", to: "Ines", since: "2023-11-04", back: false },
    ],
  });
  return [
    ada.sees(page.longest, "Drill"),
    ada.presses(button("Nov 4, 2023, change the day when Tent left")),
    ada.fills(field("Day when Tent left"), "2023-10-31"),
    ada.sees(page.longest, "Tent"),
    ada.sees(page.away, [{ what: "Drill", days: 13 }, {
      what: "Tent",
      days: 14,
    }]),
    // The page writes no day into the field while somebody types there.
    ada.sees(field("Day when Tent left").value, "2023-11-04"),
    // The browser sends this date while a person types the year 2023.
    ada.fills(field("Day when Tent left"), "0202-10-31"),
    // And this while the day does not exist yet.
    ada.sends(page.setSince, ({ read }) => ({
      loan: read(page.loans)[1],
      date: "",
    })),
    ada.sends(page.setSince, ({ read }) => ({
      loan: read(page.loans)[0],
      date: "2023-11-16",
    })).refused("handler"),
    // In the east, November 15 has begun. That counts as today.
    ada.presses(button("Nov 1, 2023, change the day when Drill left")),
    ada.lacks(field("Day when Tent left")),
    ada.fills(field("Day when Drill left"), "2023-11-15"),
    ada.sees(field("Day when Drill left").value, "2023-11-01"),
    ada.sees(page.away, [{ what: "Drill", days: 0 }, {
      what: "Tent",
      days: 14,
    }]),
  ];
});

export const returns = test("keeps the card of a thing that is back", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = LentThings({
    loans: [
      { what: "Drill", to: "Marek", since: "2023-11-01", back: false },
      { what: "Tent", to: "Ines", since: "2023-11-04", back: false },
    ],
  });
  return [
    ada.presses(button("Drill is back")),
    ben.sees(page.home, ["Drill"]),
    ben.sees(page.longest, "Tent"),
    ben.presses(button("Drill is still away")),
    ada.sees(page.home, []),
    ada.sees(page.longest, "Drill"),
    ada.presses(button("Drill is back")),
    ada.lacks(button("Drill is back")),
    ada.presses(button("Throw away the cards of what is back")),
    ada.sees(page.home, []),
    ada.sees(page.away, [{ what: "Tent" }]),
  ];
});

export const sameDay =
  test("names the first of two cards from one day", (t) => {
    const ada = t.owner("Ada");

    const page = LentThings({
      loans: [
        { what: "Drill", to: "Marek", since: "2023-11-01", back: false },
        { what: "Tent", to: "Noor", since: "2023-11-01", back: false },
      ],
    });
    return [
      ada.sees(page.longest, "Drill"),
    ];
  });
