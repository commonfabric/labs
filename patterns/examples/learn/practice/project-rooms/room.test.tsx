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
    ada.sees(room.cost, 1585),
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
    jobs: [{ what: "Lamp", price: 140, state: "open" }],
  });
  return [
    // Both pages showed an empty box when Ada and Ben pressed it.
    ada.sends(
      room.setState,
      ({ read }) => ({ job: read(room.jobs)[0], state: "done" }),
    ),
    ben.sends(
      room.setState,
      ({ read }) => ({ job: read(room.jobs)[0], state: "done" }),
    ),
    ada.sees(room.paid, 140),
    ben.presses(control("checkbox", "Done: Lamp")),
    ada.sees(room.paid, 0),
  ];
});

export const putsOff = test("a job that is put off costs nothing", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const room = Room({
    name: "Hall",
    jobs: [{ what: "Lamp", price: 140, state: "done" }],
  });
  return [
    ada.sends(
      room.forget,
      ({ read }) => ({ job: read(room.jobs)[0] }),
    ).refused("handler"),
    ada.presses(button("Not now: Lamp")),
    ada.sees(room.cost, 0),
    ada.sees(room.jobCount, 0),
    ada.presses(button("Do it after all: Lamp")),
    ada.sees(room.cost, 140),
    ada.sees(room.paid, 0),
    ada.presses(button("Not now: Lamp")),
    ada.presses(button("Forget it: Lamp")),
    ada.sees(room.jobs, []),
    ada.presses(button("Paint it clay")),
    ada.sees(room.paint, "clay"),
    cleo.lacks(button("Paint it sage")),
    cleo.sends(room.addJob, { line: "Mirror" }).refused("role"),
  ];
});
