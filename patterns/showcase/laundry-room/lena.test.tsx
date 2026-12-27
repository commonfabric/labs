/**
 * Checks Lena's line while neighbors use the laundry room. The test clock
 * starts on day 19675, a Tuesday.
 */

import { test } from "@commonfabric/pattern-language/test";

import { LaundryForLena } from "./lena/main.tsx";
import Laundry from "./main.tsx";

export const line = test("one line follows the board", (t) => {
  const lena = t.owner("Lena");
  const zofia = t.writer("Zofia");
  const board = Laundry({});
  const terminal = LaundryForLena({});
  return [
    lena.sees(terminal.line, "Not connected to a laundry."),
    lena.sends(terminal.connect, { laundry: board }),
    lena.sees(
      terminal.line,
      "Washer 1: Ines (example), Washer 2: empty | you: no flat yet | next free: today 11-15",
    ),
    lena.sends(board.settle, { flat: 7 }),
    lena.sends(board.book, { day: 19677, part: "evening", machine: 2 }),
    zofia.sends(board.settle, { flat: 3 }),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.sends(board.load, { machine: 2, inside: true }),
    lena.sees(
      terminal.line,
      "Washer 1: Ines (example), Washer 2: Flat 3 | you: Thu 19-22, washer 2 | next free: today 11-15",
    ),
    zofia.sends(board.finish, { day: 19675, part: "morning", machine: 2 }),
    lena.sees(
      terminal.line,
      "Washer 1: Ines (example), Washer 2: empty | you: Thu 19-22, washer 2 | next free: today 7-11",
    ),
  ];
});
