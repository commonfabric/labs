/**
 * Exercises Zofia's screen with a board that has the handlers of the real one
 * and no view of its own. `views.test.tsx` checks that the real board offers
 * what her screen needs.
 *
 * A test cannot press a button that sends to another instance. Where Zofia
 * would press one, a step checks that it is on the screen and the next step
 * sends its event to the board. The test clock starts on day 19675, a Tuesday.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import { BoardWithoutView } from "./testing/board.tsx";
import { LaundryForZofia } from "./zofia/main.tsx";

export const settles = test("she says which flat is hers", (t) => {
  const zofia = t.owner("Zofia");
  const board = BoardWithoutView({});
  const screen = LaundryForZofia({});
  return [
    zofia.sends(screen.connect, { laundry: board }),
    zofia.sees(screen.sentence, "Nie masz zapisanego prania"),
    zofia.fills(field("Numer mieszkania", screen), "3"),
    zofia.fills(control("button", "Dobrze", screen), ""),
    zofia.sends(board.settle, { flat: 3 }),
    zofia.lacks(field("Numer mieszkania", screen)),
    zofia.fills(control("button", "Wybierz dzień", screen), ""),
  ];
});

export const waits = test("a second person waits to be let in", (t) => {
  const greta = t.owner("Greta");
  const zofia = t.writer("Zofia");
  const board = BoardWithoutView({});
  const screen = LaundryForZofia({});
  return [
    zofia.sends(screen.connect, { laundry: board }),
    greta.sends(board.settle, { flat: 3 }),
    zofia.sends(board.settle, { flat: 3 }),
    zofia.fills(
      control("status", "Ktoś z mieszkania 3 musi to potwierdzić.", screen),
      "",
    ),
    zofia.lacks(field("Numer mieszkania", screen)),
    zofia.fills(control("button", "Inne mieszkanie", screen), ""),
    zofia.sends(board.moveOut, undefined),
    zofia.fills(field("Numer mieszkania", screen), "4"),
    zofia.sends(board.settle, { flat: 4 }),
    zofia.lacks(field("Numer mieszkania", screen)),
    // The same screen shows each person their own flat.
    greta.sees(board.myFlat, 3),
    zofia.sees(board.myFlat, 4),
  ];
});

export const finishes = test("Skończyłam frees the machine", (t) => {
  const zofia = t.owner("Zofia");
  const board = BoardWithoutView({});
  const screen = LaundryForZofia({});
  return [
    zofia.sends(screen.connect, { laundry: board }),
    zofia.sends(board.settle, { flat: 3 }),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.sends(board.repeat, {
      place: { day: 19675, part: "morning", machine: 2 },
      weekly: true,
    }),
    zofia.lacks(control("status", "Gotowe", screen)),
    zofia.fills(control("button", "Skończyłam", screen), ""),
    zofia.sends(board.finish, { day: 19675, part: "morning", machine: 2 }),
    zofia.fills(control("status", "Gotowe", screen), ""),
    zofia.lacks(button("Skończyłam", screen)),
    zofia.sees(screen.sentence, "Twoje pranie: wtorek rano, pralka 2"),
    // She pressed too early and takes it back.
    zofia.fills(control("button", "To pomyłka", screen), ""),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.lacks(control("status", "Gotowe", screen)),
    zofia.sees(screen.sentence, "Twoje pranie: dzisiaj rano, pralka 2"),
  ];
});

export const changes = test("Zmień asks for a day and then a time", (t) => {
  const zofia = t.owner("Zofia");
  const greta = t.writer("Greta");
  const board = BoardWithoutView({});
  const screen = LaundryForZofia({});
  return [
    zofia.sends(screen.connect, { laundry: board }),
    zofia.sends(board.settle, { flat: 3 }),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.sends(board.repeat, {
      place: { day: 19675, part: "morning", machine: 2 },
      weekly: true,
    }),
    greta.sends(board.settle, { flat: 17 }),
    zofia.presses(button("Zmień", screen)),
    zofia.presses(button("jutro, 15 listopada", screen)),
    // Both machines are booked tomorrow morning.
    zofia.lacks(button("rano", screen)),
    // A neighbor takes the last free machine while she reads.
    zofia.fills(control("button", "w południe", screen), ""),
    greta.sends(board.book, { day: 19676, part: "midday", machine: 2 }),
    zofia.lacks(button("w południe", screen)),
    zofia.fills(control("button", "po południu", screen), ""),
    zofia.sends(board.move, {
      from: { day: 19675, part: "morning", machine: 2 },
      to: { day: 19676, part: "afternoon", machine: 1 },
    }),
    // The questions close because the board shows her new time.
    zofia.lacks(button("po południu", screen)),
    zofia.lacks(button("Skończyłam", screen)),
    zofia.sees(screen.sentence, "Twoje pranie: jutro po południu, pralka 1"),
    wait({ days: 1 }),
    zofia.sees(screen.sentence, "Twoje pranie: dzisiaj po południu, pralka 1"),
    zofia.fills(control("button", "Skończyłam", screen), ""),
  ];
});

export const goesBack = test("Wróć leaves the booking alone", (t) => {
  const zofia = t.owner("Zofia");
  const board = BoardWithoutView({});
  const screen = LaundryForZofia({});
  return [
    zofia.sends(screen.connect, { laundry: board }),
    zofia.sends(board.settle, { flat: 3 }),
    zofia.sends(board.book, { day: 19675, part: "morning", machine: 2 }),
    zofia.sends(board.repeat, {
      place: { day: 19675, part: "morning", machine: 2 },
      weekly: true,
    }),
    zofia.presses(button("Zmień", screen)),
    zofia.presses(button("piątek, 17 listopada", screen)),
    zofia.presses(button("Wróć", screen)),
    zofia.presses(button("Wróć", screen)),
    zofia.fills(control("button", "Skończyłam", screen), ""),
    zofia.sees(screen.sentence, "Twoje pranie: dzisiaj rano, pralka 2"),
  ];
});
