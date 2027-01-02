/** Finishes rows, goes back, and starts a new piece. */

import { button, test } from "@commonfabric/pattern-language/test";
import RowCounter from "./main.tsx";

export const counts = test("starts the next repeat after the last row", (t) => {
  const ada = t.owner("Ada");
  const scarf = RowCounter({ rows: 22 });
  return [
    ada.sees(scarf.next, 7),
    ada.sees(scarf.repeat, 3),
    ada.sees(scarf.side, "right side"),
    ada.presses(button("Row finished")),
    ada.sees(scarf.next, 8),
    ada.sees(scarf.side, "wrong side"),
    ada.presses(button("Row finished")),
    ada.sees(scarf.next, 1),
    ada.sees(scarf.repeat, 4),
    ada.presses(button("Back one row")),
    ada.sees(scarf.next, 8),
    ada.sees(scarf.repeat, 3),
  ];
});

export const changesRepeat = test("keeps the rows in a new repeat", (t) => {
  const ada = t.owner("Ada");
  const scarf = RowCounter({ rows: 4, rowsPerRepeat: 2 });
  return [
    ada.sees(scarf.repeat, 3),
    ada.presses(button("Longer repeat")),
    ada.sees(scarf.repeat, 2),
    ada.sees(scarf.next, 2),
    ada.presses(button("Shorter repeat")),
    ada.presses(button("Shorter repeat")),
    // A repeat of one row is the shortest.
    ada.presses(button("Shorter repeat")),
    ada.sees(scarf.next, 1),
    ada.sees(scarf.repeat, 5),
    ada.sees(scarf.rows, 4),
  ];
});

export const stopsAtLongest = test("has at most 16 rows in a repeat", (t) => {
  const ada = t.owner("Ada");
  const scarf = RowCounter({ rows: 16, rowsPerRepeat: 16 });
  return [
    ada.presses(button("Longer repeat")),
    ada.sees(scarf.next, 1),
    ada.sees(scarf.repeat, 2),
  ];
});

export const bringsBack = test("brings back the count of a piece", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const scarf = RowCounter({});
  return [
    ada.lacks(button("Bring the old count back")),
    ada.presses(button("New piece")),
    ben.sees(scarf.rows, 0),
    ben.lacks(button("Back one row")),
    ben.lacks(button("New piece")),
    ben.presses(button("Bring the old count back")),
    ada.sees(scarf.rows, 20),
    ada.lacks(button("Bring the old count back")),
  ];
});

export const pressesTwice =
  test("keeps the old count after a second press", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const scarf = RowCounter({});
    return [
      ada.sends(scarf.startPiece, undefined),
      ben.sends(scarf.startPiece, undefined),
      ada.sends(scarf.bringBack, undefined),
      ben.sends(scarf.bringBack, undefined),
      ada.sees(scarf.rows, 20),
    ];
  });

export const readsOnly = test("lets a reader look, but not count", (t) => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const scarf = RowCounter({});
  return [
    ben.sees(scarf.next, 5),
    ben.presses(button("Row finished")).refused("role"),
    ada.sees(scarf.rows, 20),
  ];
});
