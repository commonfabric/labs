/** Uses one room without a project. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import { Room } from "./room.tsx";

export const prices = test("reads the price at the end of a line", (t) => {
  const ada = t.owner("Ada");
  const room = Room({ name: "Hall" });
  return [
    ada.fills(field("New job"), "Sand, oil and wax the floor, 1,200"),
    ada.presses(field("New job")),
    ada.sends(room.addJob, { line: "Move plug 2" }),
    ada.sends(room.addJob, { line: "Tiles, €300" }),
    ada.sends(room.addJob, { line: "Coats, hooks" }),
    ada.sends(room.addJob, { line: "   " }).refused("handler"),
    ada.sees(room.jobs, [
      { what: "Sand, oil and wax the floor", price: 1200 },
      { what: "Move plug 2", price: 0 },
      { what: "Tiles", price: 300 },
      { what: "Coats, hooks", price: 0 },
    ]),
    ada.fills(field("Price: Move plug 2"), "85"),
    ada.sees(room.sums, { cost: 1585, paid: 0, jobs: 4, done: 0 }),
    ada.sends(
      room.setPrice,
      ({ read }) => ({ job: read(room.jobs)[1], text: "a lot" }),
    ).refused("handler"),
  ];
});

export const together = test("two people tick the same job", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const room = Room({
    name: "Hall",
    jobs: [{ what: "Lamp", price: 140, done: false }],
  });
  return [
    // Both pages showed an empty box when Ada and Ben pressed it.
    ada.sends(
      room.setDone,
      ({ read }) => ({ job: read(room.jobs)[0], done: true }),
    ),
    ben.sends(
      room.setDone,
      ({ read }) => ({ job: read(room.jobs)[0], done: true }),
    ),
    ada.sees(room.sums, { paid: 140 }),
    ben.presses(control("checkbox", "Done: Lamp")),
    ada.sees(room.sums, { paid: 0 }),
  ];
});

export const leavesOut = test("leaves out only an unpaid job", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const room = Room({
    name: "Hall",
    jobs: [{ what: "Lamp", price: 140, done: true }],
  });
  return [
    // Ada's page still showed the job as open when Ben ticked it.
    ada.sends(
      room.leaveOut,
      ({ read }) => ({ job: read(room.jobs)[0], out: true }),
    ).refused("handler"),
    ada.presses(control("checkbox", "Done: Lamp")),
    ada.presses(button("Leave out: Lamp")),
    ada.sees(room.sums, { cost: 0, paid: 0, jobs: 0, done: 0 }),
    ada.presses(button("Put back: Lamp")),
    ada.sees(room.sums, { cost: 140, paid: 0, jobs: 1, done: 0 }),
    // Ben did it while Ada left it out.
    ada.presses(button("Leave out: Lamp")),
    ada.sends(
      room.setDone,
      ({ read }) => ({ job: read(room.jobs)[0], done: true }),
    ),
    ada.sees(room.sums, { cost: 140, paid: 140, jobs: 1, done: 1 }),
    ada.fills(field("Name of the room"), " Entrance "),
    ada.sees(room.name, "Entrance"),
    ada.presses(button("Paint it clay")),
    ada.sees(room.paint, "clay"),
    cleo.lacks(button("Paint it sage")),
    cleo.sends(room.addJob, { line: "Mirror" }).refused("role"),
  ];
});
