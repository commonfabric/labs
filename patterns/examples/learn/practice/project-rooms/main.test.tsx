/** Starts rooms, adds them up and leaves them out. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import ProjectRooms from "./main.tsx";

export const starts = test("the page of a room takes its jobs along", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const house = ProjectRooms({});
  return [
    ada.sees(house.sums, { cost: 22300, paid: 2850, jobs: 14, done: 6 }),
    ada.presses(button("Start the page of this room")),
    ada.lacks(button("Start the page of this room")),
    // The jobs of the kitchen count once, now from its page.
    ben.sees(house.sums, { cost: 22300, paid: 2850, jobs: 14, done: 6 }),
    // Ben has a strip of his own open.
    ben.presses(button("Attic: 0 of 2 done")),
    ben.presses(button("Start the page of this room")),
    // Ada's page still showed the button, and the second page is not made.
    ada.sends(
      house.startPage,
      ({ read }) => ({ strip: read(house.strips)[4] }),
    ),
    ada.sees(house.pages, (pages) => pages.length === 2),
    ada.sees(house.sums, { cost: 22300, paid: 2850, jobs: 14, done: 6 }),
  ];
});

export const leavesOut = test("a room that is left out can come back", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const house = ProjectRooms({});
  return [
    ada.presses(button("Start the page of this room")),
    ada.presses(button("Leave this room out")),
    // Ben pressed the same button a moment later.
    ben.sends(house.leaveOut, ({ read }) => ({
      strip: read(house.strips)[0],
      out: true,
    })),
    ben.sees(house.sums, { cost: 14400, paid: 1500, jobs: 10, done: 4 }),
    ben.lacks(button("Kitchen: 2 of 4 done")),
    ben.presses(button("Put back: Kitchen")),
    ada.sees(house.sums, { cost: 22300, paid: 2850, jobs: 14, done: 6 }),
    ada.presses(button("Kitchen: 2 of 4 done")),
  ];
});

export const adds = test("adds a room with an empty page", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const house = ProjectRooms({});
  return [
    ada.fills(field("Another room"), " Cellar "),
    ada.presses(field("Another room")),
    // The new room is open, and it has its page already.
    ada.lacks(button("Start the page of this room")),
    ada.presses(button("Cellar: No jobs yet")),
    ada.sends(house.addRoom, { name: "  " }).refused("handler"),
    ada.fills(field("Budget"), "20,000"),
    ada.fills(field("Name of the project"), " Our house "),
    ada.sees(house.title, "Our house"),
    ada.sends(house.setBudget, { text: "-5" }).refused("handler"),
    cleo.sends(house.addRoom, { name: "Pool" }).refused("role"),
    cleo.lacks(button("Start the page of this room")),
    cleo.lacks(button("Leave this room out")),
  ];
});

export const readsPages = test("a room with a page counts by its page", (t) => {
  const ada = t.owner("Ada");
  const house = ProjectRooms({ strips: [] });
  return [
    // The page is empty, and the first jobs of a kitchen do not count for it.
    ada.sends(house.addRoom, { name: "Kitchen" }),
    ada.sees(house.sums, { cost: 0, paid: 0, jobs: 0, done: 0 }),
    ada.presses(button("Kitchen: No jobs yet")),
  ];
});

export const strange = test("takes only an amount as the budget", (t) => {
  const ada = t.owner("Ada");
  const house = ProjectRooms({});
  return [
    ada.sends(house.setBudget, { text: "much" }).refused("handler"),
    ada.sends(house.setBudget, { text: "1e99" }).refused("handler"),
  ];
});
