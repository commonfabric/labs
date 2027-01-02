/**
 * Lets time pass and kilometers add up, and checks which limit comes first.
 *
 * The clock of a test starts on November 14, 2023.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import CarCare from "./main.tsx";

export const distance = test("the distance can come first", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    // 4,000 km in 100 days.
    readings: [
      { vehicle: "Car", km: 10000, day: "2023-08-06" },
      { vehicle: "Car", km: 14000, day: "2023-11-14" },
    ],
    services: [
      {
        vehicle: "Car",
        name: "Oil",
        months: 12,
        km: 5000,
        day: "2023-08-06",
        at: 10000,
      },
      {
        vehicle: "Car",
        name: "Wipers",
        months: 4,
        day: "2023-08-06",
        at: 10000,
      },
    ],
  });
  return [
    ada.sees(page.services, [
      { name: "Wipers", due: "due in 22 days", byDate: true },
      {
        name: "Oil",
        due: "due in about 25 days",
        byDate: false,
        date: "August 6, 2024",
        km: "15,000 km",
      },
    ]),
    // The car moves on, also if nobody reads the odometer.
    wait({ days: 30 }),
    ada.sees(page.services, [
      { name: "Wipers", due: "8 days late" },
      { name: "Oil", due: "due about now" },
    ]),
    ada.fills(field("Odometer today"), "15 200 km"),
    ada.presses(button("Save")),
    ada.sees(page.services, [
      { name: "Wipers" },
      { name: "Oil", due: "200 km over", byDate: false },
    ]),
  ];
});

export const date = test("with few kilometers, the date comes first", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    readings: [
      { vehicle: "Car", km: 30000, day: "2022-11-14" },
      { vehicle: "Car", km: 30100, day: "2023-11-14" },
    ],
    services: [
      {
        vehicle: "Car",
        name: "Oil",
        months: 12,
        km: 15000,
        day: "2022-12-01",
        at: 30000,
      },
      {
        vehicle: "Car",
        name: "Tires",
        km: 10000,
        day: "2022-12-01",
        at: 30000,
      },
    ],
  });
  return [
    ada.sees(page.services, [
      { name: "Oil", due: "due in 17 days", byDate: true },
      // At 100 km a year, 9,900 km take too long for a date.
      { name: "Tires", due: "due in 9,900 km" },
    ]),
    wait({ days: 17 }),
    ada.sees(page.services, [{ due: "due today" }, { name: "Tires" }]),
    wait({ days: 1 }),
    ada.sees(page.services, [{ due: "1 day late" }, { name: "Tires" }]),
    ada.presses(button("Done: Oil")),
    ada.sees(page.services, [{ due: "due in 12 months" }, { name: "Tires" }]),
  ];
});

export const parked = test("a parked car has no usual day", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    readings: [
      { vehicle: "Car", km: 30000, day: "2023-08-14" },
      { vehicle: "Car", km: 30000, day: "2023-11-14" },
    ],
    services: [
      { vehicle: "Car", name: "Tires", km: 900, day: "2023-08-01", at: 30000 },
    ],
  });
  return [
    ada.sees(page.services, [{ due: "due in 900 km" }]),
    ada.fills(field("Odometer today"), "30,900"),
    ada.presses(button("Save")),
    ada.sees(page.services, [{ due: "due now" }]),
  ];
});

export const pace = test("the last year gives the usual day", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    readings: [
      { vehicle: "Car", km: 1000, day: "2020-11-14" },
      { vehicle: "Car", km: 41000, day: "2022-11-14" },
      { vehicle: "Bicycle", km: 100, day: "2023-11-10" },
      { vehicle: "Bicycle", km: 500, day: "2023-11-14" },
      // 10 km a day.
      { vehicle: "Car", km: 44650, day: "2023-11-14" },
    ],
    services: [
      { vehicle: "Car", name: "Tires", km: 5000, day: "2022-11-14", at: 41000 },
      {
        vehicle: "Car",
        name: "Oil",
        months: 6,
        km: 1000,
        day: "2023-01-01",
        at: 41000,
      },
      { vehicle: "Bicycle", name: "Chain", km: 1000, day: "2023-11-10", at: 0 },
    ],
  });
  return [
    ada.sees(page.services, [
      // Both limits are behind. The date says more.
      { name: "Oil", due: "4 months late", byDate: true },
      { name: "Tires", due: "due in about 4 months" },
    ]),
    ada.presses(button("Bicycle")),
    // A trip of four days is no usual day.
    ada.sees(page.services, [{ name: "Chain", due: "due in 500 km" }]),
    ada.presses(button("Done: Chain")),
    ada.sees(page.services, [{ name: "Chain", km: "1,500 km" }]),
  ];
});

export const lower = test("a lower reading has to be confirmed", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    readings: [
      { vehicle: "Car", km: 50000, day: "2023-06-01" },
      { vehicle: "Car", km: 510000, day: "2023-10-01" },
    ],
  });
  return [
    ada.lacks(button("Remove that reading and save")),
    ada.fills(field("Odometer today"), "500"),
    ada.lacks(button("Remove that reading and save")),
    ada.fills(field("Odometer today"), "52.300"),
    ada.sees(
      page.hint,
      "That is less than on October 1, 2023. Is one of the two wrong?",
    ),
    ada.presses(button("Save")).refused("handler"),
    ada.sees(page.km, 510000),
    ada.presses(button("Remove that reading and save")),
    ada.sees(page.km, 52300),
    // The reading of June is lower, so it stays and still gives the pace.
    ada.sees(page.readings, [{ km: 50000 }, { km: 52300 }]),
    ada.fills(field("Odometer today"), "52300.5"),
    ada.sees(page.hint, "Type whole kilometers, such as 70310."),
    ada.presses(button("Save")).refused("handler"),
    ada.fills(field("Odometer today"), " "),
    ada.presses(control("form", "New reading")),
    ada.sees(page.km, 52300),
  ];
});

export const undone =
  test("takes back a service, also after two presses", (t) => {
    const ada = t.owner("Ada");
    const page = CarCare({
      readings: [{ vehicle: "Bicycle", km: 800, day: "2023-10-01" }],
      services: [
        {
          vehicle: "Bicycle",
          name: "Chain",
          months: 6,
          day: "2023-05-01",
          at: 100,
        },
      ],
    });
    return [
      ada.sees(page.services, []),
      ada.presses(button("Bicycle")),
      ada.sees(page.services, [{ due: "13 days late" }]),
      ada.presses(button("Change Chain")),
      ada.presses(button("Done: Chain")),
      // The field would still show the day before.
      ada.lacks(field("Last done on")),
      ada.presses(button("Done: Chain")),
      ada.sees(page.stored, [{ day: "2023-11-14", at: 800 }]),
      ada.presses(button("Change Chain")),
      ada.sees(field("Last done on").value, "2023-11-14"),
      ada.presses(button("Undo")),
      ada.lacks(field("Last done on")),
      ada.sees(page.stored, [{ day: "2023-05-01", at: 100 }]),
      ada.lacks(button("Undo")),
    ];
  });

export const changes = test("changes the limits of a new service", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    readings: [{ vehicle: "Car", km: 800, day: "2023-10-01" }],
    services: [],
  });
  return [
    ada.fills(field("Another service"), " Polish "),
    ada.presses(field("Another service")),
    ada.sees(page.services, [{ name: "Polish", date: "November 14, 2024" }]),
    ada.sends(
      page.setMonths,
      ({ read }) => ({ service: read(page.stored)[0], value: "" }),
    ).refused("handler"),
    ada.fills(field("Due after kilometers"), "5000"),
    ada.fills(field("Due after months"), ""),
    ada.sees(page.services, [{ name: "Polish", date: "", km: "5,800 km" }]),
    // A day that has begun in Sydney only, and one that has begun nowhere.
    ada.fills(field("Last done on"), "2023-11-15"),
    ada.sends(
      page.setDay,
      ({ read }) => ({ service: read(page.stored)[0], value: "2023-11-16" }),
    ).refused("handler"),
    ada.sees(page.stored, [{ day: "2023-11-15" }]),
    // The page writes no day into the field while somebody types there.
    ada.sees(field("Last done on").value, "2023-11-14"),
    ada.presses(button("Remove")),
    ada.presses(button("Yes, remove it")),
    ada.sees(page.services, []),
  ];
});

export const full = test("keeps the page small enough to open", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({
    services: [
      { vehicle: "Car", name: "1", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "2", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "3", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "4", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "5", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "6", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "7", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "8", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "9", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "10", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "11", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "12", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "13", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "14", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "15", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "16", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "17", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "18", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "19", km: 900, day: "2023-08-01", at: 3 },
      { vehicle: "Car", name: "20", km: 900, day: "2023-08-01", at: 3 },
    ],
  });
  return [
    ada.fills(field("Another service"), "21"),
    ada.presses(field("Another service")).refused("handler"),
    ada.presses(button("Change 20")),
    ada.presses(button("Remove")),
    ada.presses(button("Yes, remove it")),
    ada.presses(field("Another service")),
    ada.sees(page.stored, (all) => all.length === 20),
  ];
});

export const strange = test("takes only whole months", (t) => {
  const ada = t.owner("Ada");
  const page = CarCare({});
  return [
    ada.sends(page.setMonths, ({ read }) => ({
      service: read(page.stored)[0],
      value: "1.5",
    })).refused("handler"),
    ada.sends(page.setMonths, ({ read }) => ({
      service: read(page.stored)[0],
      value: "-3",
    })).refused("handler"),
  ];
});
