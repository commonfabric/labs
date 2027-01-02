/** Two people play, others watch, and the server keeps the rules. */

import { button, test, wait } from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import FourInARow from "./main.tsx";

export const plays = test("two people play until one has four", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const game = FourInARow({});
  return [
    ada.sees(game.detail, "The board shows an example. Red has four in a row."),
    ada.lacks(button("Play red")),
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    ada.presses(button("Play red")),
    ben.sees(game.status, "Waiting for a second player"),
    ben.lacks(button("Play red")),
    ben.presses(button("Play yellow")),
    ada.sees(game.status, "Your turn"),
    ben.sees(game.status, "Ada’s turn"),
    ada.presses(button("Column 4")),
    ada.sees(game.status, "Ben’s turn"),
    ben.sees(game.status, "Your turn"),
    ben.presses(button("Column 5")),
    ada.presses(button("Column 4")),
    ben.presses(button("Column 5")),
    ada.presses(button("Column 4")),
    ben.presses(button("Column 5")),
    ada.presses(button("Column 4")),
    ada.sees(game.status, "You win!"),
    ben.sees(game.status, "Ada wins!"),
    ben.sees(game.won, [17, 24, 31, 38]),
    ben.sees(game.players, [
      { name: "Ada", games: 1 },
      { name: "Ben", games: 0 },
    ]),
    ben.lacks(button("Column 1")),
    // Leaving after the game costs nothing.
    ben.sends(game.standUp, undefined),
    ada.sees(game.detail, "Ben has left the board."),
    ada.sees(game.scores, [
      { one: "Ada", oneWon: 1, two: "Ben", twoWon: 0, drawn: 0 },
    ]),
  ];
});

export const refuses = test("the server refuses a wrong move", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const dan = t.reader("Dan");
  const game = FourInARow({});
  return [
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    cleo.sends(game.join, { name: "Cleo" }),
    ada.sends(game.sit, { side: "red" }),
    // Nobody can play alone.
    ada.sends(game.drop, { column: 1, after: "" }).refused("handler"),
    ben.sends(game.sit, { side: "yellow" }),
    // Ben is not the one who begins.
    ben.sends(game.drop, { column: 1, after: "" }).refused("handler"),
    // Cleo and Dan have no seat.
    cleo.sends(game.drop, { column: 1, after: "" }).refused("handler"),
    dan.sends(game.drop, { column: 1, after: "" }).refused("handler"),
    // There are no such columns.
    ada.sends(game.drop, { column: 0, after: "" }).refused("handler"),
    ada.sends(game.drop, { column: 8, after: "" }).refused("handler"),
    ada.sends(game.drop, { column: 1.5, after: "" }).refused("handler"),
    ada.sends(game.drop, { column: 1, after: "" }),
    ada.sends(game.drop, { column: 2, after: "1" }).refused("handler"),
    ben.sends(game.drop, { column: 1, after: "1" }),
    ada.sends(game.drop, { column: 1, after: "11" }),
    ben.sends(game.drop, { column: 1, after: "111" }),
    ada.sends(game.drop, { column: 1, after: "1111" }),
    ben.sends(game.drop, { column: 1, after: "11111" }),
    // The first column has six pieces now.
    ada.sends(game.drop, { column: 1, after: "111111" }).refused("handler"),
    ben.sees(game.moves, "111111"),
  ];
});

export const together = test("of two presses at once, one counts", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const game = FourInARow({});
  return [
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    ada.sends(game.sit, { side: "red" }),
    // Ben's page still showed the red seat as empty.
    ben.sends(game.sit, { side: "red" }).refused("handler"),
    ada.sends(game.sit, { side: "red" }),
    ada.sends(game.sit, { side: "yellow" }).refused("handler"),
    ben.sends(game.sit, { side: "yellow" }),
    // Ada presses one column twice, and then another one at the same time.
    ada.sends(game.drop, { column: 4, after: "" }),
    ada.sends(game.drop, { column: 4, after: "" }),
    ada.sends(game.drop, { column: 3, after: "" }).refused("handler"),
    ben.sees(game.moves, "4"),
    ben.sends(game.drop, { column: 4, after: "4" }),
    // It is Ada's turn again, but this press belongs to an older board.
    ada.sends(game.drop, { column: 3, after: "" }).refused("handler"),
    ben.sees(game.moves, "44"),
  ];
});

export const score = test("the next game begins with the other player", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const game = FourInARow({});
  return [
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    ada.sends(game.sit, { side: "red" }),
    ben.sends(game.sit, { side: "yellow" }),
    ada.sends(game.nextGame, undefined),
    ada.sends(game.drop, { column: 1, after: "" }),
    ada.sends(game.nextGame, undefined).refused("handler"),
    ben.sends(game.drop, { column: 2, after: "1" }),
    ada.sends(game.drop, { column: 1, after: "12" }),
    ben.sends(game.drop, { column: 2, after: "121" }),
    ada.sends(game.drop, { column: 1, after: "1212" }),
    ben.sends(game.drop, { column: 2, after: "12121" }),
    ada.sends(game.drop, { column: 1, after: "121212" }),
    // The game is over, for the last column too.
    ben.sends(game.drop, { column: 2, after: "1212121" }).refused("handler"),
    cleo.sends(game.nextGame, undefined).refused("handler"),
    cleo.lacks(button("Next game")),
    ben.presses(button("Next game")),
    // Ada pressed at the same time. It is still the same new game.
    ada.sends(game.nextGame, undefined),
    ben.sees(game.status, "Your turn"),
    ada.sends(game.drop, { column: 1, after: "" }).refused("handler"),
    ben.sends(game.drop, { column: 1, after: "" }),
    ada.sends(game.drop, { column: 2, after: "1" }),
    ben.sends(game.drop, { column: 1, after: "12" }),
    ada.sends(game.drop, { column: 2, after: "121" }),
    ben.sends(game.drop, { column: 1, after: "1212" }),
    ada.sends(game.drop, { column: 2, after: "12121" }),
    ben.sends(game.drop, { column: 1, after: "121212" }),
    ada.sees(game.scores, [
      { one: "Ada", oneWon: 1, two: "Ben", twoWon: 1, drawn: 0 },
    ]),
  ];
});

export const draw = test("a full board without four is a draw", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  // A board with one empty cell, at the top of the second column.
  const game = FourInARow({
    moves: "25777131474464721415461763362331365655522",
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
    ],
    seats: [{ side: "red", by: ada }, { side: "yellow", by: ben }],
    pairs: [{ one: ben, two: ada, oneWon: 2, twoWon: 3, drawn: 0, at: 0 }],
    first: "red",
  });
  return [
    ben.sees(game.status, "Your turn"),
    ben.presses(button("Column 2")),
    ada.sees(game.status, "The board is full. Nobody wins."),
    ada.sees(game.scores, [
      { one: "Ben", oneWon: 2, two: "Ada", twoWon: 3, drawn: 1 },
    ]),
    ada.presses(button("Next game")),
    // Ada began the full one.
    ben.sees(game.status, "Your turn"),
  ];
});

export const lines = test("four count in every direction", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const game = FourInARow({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben" },
    ],
    seats: [{ side: "red", by: ada }, { side: "yellow", by: ben }],
    pairs: [{ one: ada, two: ben, oneWon: 0, twoWon: 0, drawn: 0, at: 0 }],
    moves: "112233",
  });
  const rising = FourInARow({
    pairs: [{ one: ada, two: ben, oneWon: 0, twoWon: 0, drawn: 0, at: 0 }],
    moves: "455637243541375",
  });
  const falling = FourInARow({
    pairs: [{ one: ada, two: ben, oneWon: 0, twoWon: 0, drawn: 0, at: 0 }],
    moves: "544225334234132",
  });
  // Red has two at the right edge, and two at the left edge one line below.
  const edges = FourInARow({
    pairs: [{ one: ada, two: ben, oneWon: 0, twoWon: 0, drawn: 0, at: 0 }],
    moves: "1627637",
  });
  return [
    ada.sees(edges.won, []),
    ada.sees(game.won, []),
    ada.sees(game.status, "Your turn"),
    ada.presses(button("Column 4", game)),
    ada.sees(game.won, [38, 37, 36, 35]),
    ada.sees(rising.won, (cells) => cells.length === 4),
    ada.sees(falling.won, (cells) => cells.length === 4),
  ];
});

export const leaves = test("who leaves in the middle loses the game", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const game = FourInARow({});
  return [
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    cleo.sends(game.join, { name: "Cleo" }),
    ada.sends(game.sit, { side: "red" }),
    ben.sends(game.sit, { side: "yellow" }),
    ada.presses(button("Column 4")),
    ben.presses(button("Column 4")),
    ben.presses(button("Leave the board")),
    ben.presses(button("Stay")),
    ben.presses(button("Leave the board")),
    ben.presses(button("Yes, leave")),
    // The second press of two finds no seat.
    ben.sends(game.standUp, undefined),
    ada.sees(game.detail, "Ben has left the board and lost that game."),
    cleo.presses(button("Play yellow")),
    // Ada has waited, so she begins.
    cleo.sees(game.status, "Ada’s turn"),
    cleo.sends(game.drop, { column: 4, after: "" }).refused("handler"),
    cleo.sees(game.moves, ""),
    cleo.sends(game.standUp, undefined),
    ben.sends(game.sit, { side: "yellow" }),
    ada.sees(game.players, [
      { name: "Ada", games: 1 },
      { name: "Ben", games: 0 },
    ]),
    // Everybody leaves, and somebody who has left sits down again.
    ben.sends(game.standUp, undefined),
    ada.sends(game.standUp, undefined),
    cleo.sees(game.detail, "Ada has left the board."),
    ada.presses(button("Play yellow")),
    cleo.sees(game.status, "Waiting for a second player"),
    cleo.sees(game.detail, ""),
    // Whoever has waited begins, with either color.
    cleo.presses(button("Play red")),
    cleo.sees(game.status, "Ada’s turn"),
    // The game with Cleo does not count, because nobody had made a move.
    ada.sees(game.scores, [{ one: "Ada", oneWon: 1, two: "Ben", twoWon: 0 }]),
  ];
});

export const waits = test("a seat is free again after three days", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const dan = t.writer("Dan");
  const game = FourInARow({});
  return [
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    cleo.sends(game.join, { name: "Cleo" }),
    ada.sends(game.sit, { side: "red" }),
    ben.sends(game.sit, { side: "yellow" }),
    ada.presses(button("Column 4")),
    ben.presses(button("Column 4")),
    // The three days begin with the last move.
    wait({ hours: 48 }),
    ada.presses(button("Column 4")),
    wait({ hours: 71 }),
    cleo.lacks(button("Free the yellow seat")),
    cleo.sends(game.freeSeat, { side: "yellow" }).refused("handler"),
    wait({ hours: 2 }),
    // Ada waits for Ben, so nobody can take her seat.
    cleo.lacks(button("Free the red seat")),
    cleo.sends(game.freeSeat, { side: "red" }).refused("handler"),
    dan.sends(game.freeSeat, { side: "yellow" }).refused("handler"),
    cleo.presses(button("Free the yellow seat")),
    ada.sees(game.detail, "Ben has left the board and lost that game."),
    cleo.presses(button("Play yellow")),
    ada.sees(game.status, "Your turn"),
    ben.sends(game.drop, { column: 1, after: "" }).refused("handler"),
    ada.sees(game.scores, (rows) => rows[0].oneWon === 1),
  ];
});

export const watches = test("others watch the same board", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const dan = t.reader("Dan");
  const game = FourInARow({});
  return [
    ada.sends(game.join, { name: "Ada" }),
    ben.sends(game.join, { name: "Ben" }),
    ada.sends(game.sit, { side: "red" }),
    ben.sends(game.sit, { side: "yellow" }),
    ada.presses(button("Column 4")),
    dan.sees(game.moves, "4"),
    dan.sees(game.status, "Ben’s turn"),
    dan.lacks(button("Column 4")),
    dan.lacks(button("Leave the board")),
    // Without a name there is no seat, and a reader cannot store a name.
    dan.sends(game.sit, { side: "red" }).refused("handler"),
    dan.sends(game.join, { name: "Dan" }).refused("role"),
  ];
});

export const profiles = test("a player appears as in their profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const game = FourInARow({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(game.join, {}),
    ada.sends(game.sit, { side: "red" }),
    ada.sends(profile.rename, { displayName: "Ada L." }),
    ben.sees(game.players, (p) => p[0].name === "Ada L."),
  ];
});
