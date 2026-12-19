/** Exercises nested fleet values crossing both pattern and viewer boundaries. */

import {
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** A nested record and an array inside each element of a fleet. */
type Ship = {
  /** Number supplied by the fixture. */
  id: number;

  /** Name that distinguishes equally sized fleets. */
  name: string;

  /** First square occupied by the ship. */
  start: { row: number; col: number };

  /** One hit flag per square. */
  hits: boolean[];
};

/** The value a player replaces in the shared match. */
type Fleet = {
  /** Player who placed the ships. */
  label: string;

  /** Empty before placement. */
  ships: Ship[];
};

/** Both views read the opposing player's field. */
type Boards = {
  /** Fleet visible in the second view. */
  fleet1: Fleet | undefined;

  /** Fleet visible in the first view. */
  fleet2: Fleet | undefined;
};

const placeFleet1 = handler<void, Boards>((_, s) => {
  s.fleet1 = {
    label: "Alice",
    ships: [{
      id: 1,
      name: "A-Ship1",
      start: { row: 0, col: 0 },
      hits: [false, false],
    }, { id: 2, name: "A-Ship2", start: { row: 2, col: 3 }, hits: [true] }],
  };
});

const placeFleet2 = handler<void, Boards>((_, s) => {
  s.fleet2 = {
    label: "Bob",
    ships: [{
      id: 10,
      name: "B-Ship1",
      start: { row: 5, col: 5 },
      hits: [false, true, false, false],
    }, { id: 11, name: "B-Ship2", start: { row: 7, col: 1 }, hits: [false] }],
  };
});

const FleetView = pattern((s: PatternState<{ other: Fleet | undefined }>) => ({
  otherShips: s.other?.ships,
  otherShipCount: s.other === undefined ? 0 : s.other.ships.length,
}));

/** Binds two child views before either principal places a fleet. */
export default pattern((s: PatternState<Boards>) => {
  const first = FleetView({ other: s.fleet2 });
  const second = FleetView({ other: s.fleet1 });
  return {
    placeFleet1: placeFleet1(s),
    placeFleet2: placeFleet2(s),
    player1View: {
      otherShips: first.otherShips,
      otherShipCount: first.otherShipCount,
    },
    player2View: {
      otherShips: second.otherShips,
      otherShipCount: second.otherShipCount,
    },
  };
});
