/**
 * Starts rooms, adds them up and leaves them out. room.test.tsx uses the
 * controls of a room, and a room that is closed needs a second space, which a
 * test does not have.
 */

import { button, field, test } from "@commonfabric/pattern-language/test";

import ProjectRooms from "./main.tsx";
import { Room } from "./room.tsx";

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

export const addsUp = test("the sums follow a room", (t) => {
  const ada = t.owner("Ada");
  const house = ProjectRooms({ strips: [], ideas: [] });
  const shed = Room({
    name: "Shed",
    paint: "sage",
    jobs: [{ what: "New roof", price: 900, state: "open" }],
  });
  return [
    ada.sees(house.sums, { cost: 0, paid: 0, jobs: 0, done: 0 }),
    ada.sends(house.bringRoom, { room: shed }),
    ada.sees(house.sums, { cost: 900, paid: 0, jobs: 1, done: 0 }),
    ada.sends(shed.addJob, { line: "A lock, 45" }),
    ada.sends(shed.setState, ({ read }) => ({
      job: read(shed.jobs)[0],
      state: "done",
    })),
    ada.sees(house.sums, { cost: 945, paid: 900, jobs: 2, done: 1 }),
    ada.sends(shed.rename, { name: " Garden shed " }),
    ada.presses(button("Garden shed: 1 of 2 done", house)),
    // The same room twice would count twice.
    ada.sends(house.bringRoom, { room: shed }),
    ada.sees(house.strips, (strips) => strips.length === 1),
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
    ada.presses(button("Cellar: No jobs yet")),
    ada.sends(house.addRoom, { name: "  " }).refused("handler"),
    ada.fills(field("Budget"), "20,000"),
    ada.sends(house.setBudget, { text: "-5" }).refused("handler"),
    cleo.sends(house.addRoom, { name: "Pool" }).refused("role"),
    cleo.lacks(button("Start the page of this room")),
    cleo.lacks(button("Leave this room out")),
  ];
});
