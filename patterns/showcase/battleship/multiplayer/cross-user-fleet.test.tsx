/** Each writer reads the other writer's ship through a child pattern. */

import { test } from "@commonfabric/pattern-language/test";

import Boards from "./fleet-fixture.ts";

/** The nested coordinate and every hit flag survive both writes. */
export const fleets =
  test("reads the opponent's nested fleet across users", (t) => {
    const alice = t.owner("Alice");
    const bob = t.writer("Bob");
    const boards = Boards({});
    return [
      alice.sees(boards.player1View, {
        otherShipCount: 0,
        otherShips: undefined,
      }),
      bob.sees(boards.player2View, {
        otherShipCount: 0,
        otherShips: undefined,
      }),
      alice.sends(boards.placeFleet1, undefined),
      bob.sees(boards.player2View, {
        otherShipCount: 2,
        otherShips: [{
          name: "A-Ship1",
          id: 1,
          start: { row: 0, col: 0 },
          hits: [false, false],
        }, { id: 2, name: "A-Ship2", start: { row: 2, col: 3 }, hits: [true] }],
      }),
      bob.sends(boards.placeFleet2, undefined),
      alice.sees(boards.player1View, {
        otherShipCount: 2,
        otherShips: [{
          name: "B-Ship1",
          id: 10,
          start: { row: 5, col: 5 },
          hits: [false, true, false, false],
        }, {
          id: 11,
          name: "B-Ship2",
          start: { row: 7, col: 1 },
          hits: [false],
        }],
      }),
      bob.sees(boards.player2View, {
        otherShipCount: 2,
        otherShips: [{
          name: "A-Ship1",
          id: 1,
          start: { row: 0, col: 0 },
          hits: [false, false],
        }, { id: 2, name: "A-Ship2", start: { row: 2, col: 3 }, hits: [true] }],
      }),
    ];
  });
