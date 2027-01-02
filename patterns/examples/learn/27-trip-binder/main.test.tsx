/**
 * Starts pages, adds days and takes them out. `cf test` shows the values of an
 * instance that a handler created, and day-page.test.tsx uses its controls.
 */

import { button, test } from "@commonfabric/pattern-language/test";
import TripBinder from "./main.tsx";

export const startsPages = test("starts the page of a day once", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const binder = TripBinder({});
  return [
    ada.presses(button("Start this page")),
    // The first plan of the page comes from the idea for that day.
    ben.sees(binder.days, [
      { place: "Alfama", left: 1 },
      { place: "Belém", left: undefined },
      { place: "Sintra", left: undefined },
      { place: "Cascais", left: undefined },
    ]),
    ada.lacks(button("Start this page")),
    // Each person turns the pages in their own tab.
    ben.presses(button("Day 3: Sintra")),
    ben.presses(button("Start this page")),
    ada.lacks(button("Start this page")),
  ];
});

export const onePage = test("two people start the same page", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const binder = TripBinder({ days: [{ place: "Alfama", idea: "Tram 28" }] });
  return [
    ada.sends(binder.startPage, ({ read }) => ({
      day: read(binder.days)[0].day,
    })),
    ben.sends(binder.startPage, ({ read }) => ({
      day: read(binder.days)[0].day,
    })),
    ada.sees(binder.pages, (pages) => pages.length === 1),
  ];
});

export const addsDays = test("adds a day with an empty page", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const binder = TripBinder({ days: [] });
  return [
    cleo.sends(binder.addDay, { place: "Setúbal" }).refused("role"),
    ada.sends(binder.addDay, { place: " " }).refused("handler"),
    ada.sends(binder.addDay, { place: " Setúbal " }),
    ada.sees(binder.days, [{ place: "Setúbal", left: 0 }]),
    ada.sends(binder.addDay, { place: "Sesimbra" }),
    ada.presses(button("Take this day out")),
    ada.sees(binder.days, [{ place: "Setúbal" }]),
    // A second quick press must not take out the day that shows now.
    ada.lacks(button("Take this day out")),
    ada.presses(button("Day 1: Setúbal")),
    ada.presses(button("Take this day out")),
    ada.sees(binder.days, []),
  ];
});
