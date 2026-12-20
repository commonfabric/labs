/** Checks live status across principals and sessions with the test clock. */

import {
  button,
  control,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import PresenceStatus from "./main.tsx";

/** Each session can replace or clear only its own status. */
export const statuses = test("shows active statuses to every reader", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cam = t.reader("Cam");
  const tab = ada.session("Other tab");
  const app = PresenceStatus({});
  return [
    ada.presses(button("Available")),
    ben.presses(button("Busy")),
    ben.sees(control("status", "Live status", app).all.textContent, [
      "Busy",
      "Available",
    ]),
    cam.sees(control("status", "Live status").all.textContent, [
      "Available",
      "Busy",
    ]),
    tab.presses(button("Available")),
    cam.sees(control("status", "Live status").count, 3),
    ada.presses(button("Clear")),
    cam.sees(control("status", "Live status").all.textContent, [
      "Busy",
      "Available",
    ]),
    wait({ minutes: 30 }),
    ben.presses(button("Available")),
    ada.presses(button("Busy")),
    cam.sees(control("status", "Live status").all.textContent, [
      "Available",
      "Available",
      "Busy",
    ]),
    wait({ minutes: 30 }),
    cam.sees(control("status", "Live status").all.textContent, [
      "Available",
      "Busy",
    ]),
    wait({ minutes: 30 }),
    cam.sees(control("status", "Live status").count, 0),
    ben.sees(control("status", "Live status").count, 0),
    tab.presses(button("Busy")),
    cam.sees(control("status", "Live status").textContent, "Busy"),
  ];
});
