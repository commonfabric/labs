/** What the page stores, and what a player can do. */

import {
  type Default,
  handler,
  type PatternState,
  type PerSession,
  type Principal,
} from "@commonfabric/pattern-language";

import type { People } from "../../people.ts";
import {
  COLUMNS,
  heightOf,
  isFull,
  onTurn,
  other,
  ROWS,
  type Side,
  winningCells,
} from "./board.ts";

/** Somebody sits at the board. There are at most two seats, one of each color. */
export interface Seat {
  side: Side;
  by: Principal;
}

/** The score between two people. It stays when one of them stands up. */
export interface Pair {
  one: Principal;
  two: Principal;
  oneWon: number;
  twoWon: number;
  drawn: number;

  /** When they finished their last game, in seconds since 1970. */
  at: number;
}

export interface State extends People {
  seats: Default<Seat[], []>;

  /** The column of each move of this game, as `board.ts` describes. */
  moves: Default<string, "">;

  /** Who began this game. The next one begins with the other player. */
  first: Default<Side, "red">;

  /** When somebody last sat down or moved, in seconds since 1970. */
  since: Default<number, 0>;

  pairs: Default<Pair[], []>;

  /** Who stood up last, and whether the other player won the game by that. */
  left?: { by: Principal; lost: boolean };

  /** Whether this tab asks before its person stands up. */
  asking: PerSession<Default<boolean, false>>;
}

/** Three days in seconds. After that time without a move, a seat can be freed. */
export const PATIENCE = 259200;

export function pairOf(
  pairs: readonly Pair[],
  a: Principal,
  b: Principal,
): Pair | undefined {
  return pairs.find((p) =>
    (p.one === a && p.two === b) || (p.one === b && p.two === a)
  );
}

export function isOver(moves: string): boolean {
  return isFull(moves) || winningCells(moves).length > 0;
}

/** Counts the game for a player, or as a draw without one. */
function count(s: PatternState<State>, time: number, winner?: Principal) {
  const [a, b] = [s.seats[0], s.seats[1]];
  if (a === undefined || b === undefined) return;
  const pair = pairOf(s.pairs, a.by, b.by);
  if (pair === undefined) return;
  pair.at = time;
  if (winner === undefined) pair.drawn += 1;
  else if (winner === pair.one) pair.oneWon += 1;
  else pair.twoWon += 1;
}

/**
 * Ends the game without one of its players. The other one wins it, but only if
 * both have made a move.
 */
function vacate(s: PatternState<State>, seat: Seat, time: number) {
  const rest = s.seats.find((one) => one.side !== seat.side);
  const lost = rest !== undefined && s.moves.length >= 2 && !isOver(s.moves);
  if (rest !== undefined && lost) count(s, time, rest.by);
  s.left = { by: seat.by, lost };
  s.seats.remove(seat);
}

/**
 * Takes an empty seat. The game begins as soon as both seats are taken, with the
 * player who has waited. The other one has just pressed a button, and the second
 * press of a double click can hit the board.
 */
export const sit = handler<{ side: Side }, State>(
  ({ side }, s, { issuer, time }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    const mine = s.seats.find((seat) => seat.by === issuer);
    if (mine !== undefined) {
      // The second of two quick presses finds the sender's own seat.
      if (mine.side === side) return;
      throw new Error("You have the other seat already.");
    }
    if (s.seats.some((seat) => seat.side === side)) {
      throw new Error("Somebody else has just taken this seat.");
    }
    const rival = s.seats.at(0);
    s.seats.push({ side, by: issuer });
    s.since = time;
    // Without this, somebody who leaves and comes back would still have left.
    s.left = undefined;
    if (rival === undefined) return;
    s.moves = "";
    s.first = rival.side;
    if (pairOf(s.pairs, rival.by, issuer) === undefined) {
      s.pairs.push({
        one: rival.by,
        two: issuer,
        oneWon: 0,
        twoWon: 0,
        drawn: 0,
        at: time,
      });
    }
  },
);

/**
 * Drops a piece. The server runs one event after the other, so the second of
 * two presses always finds the piece of the first one. `after` has the moves
 * that the page showed when its person chose the column.
 */
export const drop = handler<{ column: number; after: string }, State>(
  ({ column, after }, s, { issuer, time }) => {
    const seat = s.seats.find((one) => one.by === issuer);
    if (seat === undefined) throw new Error("Take a seat to play.");
    // The same press twice. The piece lies where the person wanted it.
    if (s.moves === `${after}${column}`) return;
    if (s.seats.length < 2) throw new Error("Wait for a second player.");
    if (isOver(s.moves)) throw new Error("This game is over.");
    if (onTurn(s.moves, s.first) !== seat.side) {
      throw new Error("It is the turn of the other player.");
    }
    if (s.moves !== after) {
      throw new Error("The board has changed. Look at it again.");
    }
    if (!Number.isInteger(column) || column < 1 || column > COLUMNS) {
      throw new Error("There is no such column.");
    }
    if (heightOf(s.moves, column) >= ROWS) {
      throw new Error("This column is full.");
    }
    s.moves = `${s.moves}${column}`;
    s.since = time;
    if (winningCells(s.moves).length > 0) count(s, time, issuer);
    else if (isFull(s.moves)) count(s, time);
  },
);

/** Clears the board. The player who did not begin the last game begins. */
export const nextGame = handler<void, State>((_, s, { issuer, time }) => {
  if (!s.seats.some((seat) => seat.by === issuer)) {
    throw new Error("Only the two players can begin a game.");
  }
  if (s.seats.length < 2) throw new Error("Wait for a second player.");
  // Both players can press at once. The second press finds the new game.
  if (s.moves === "") return;
  if (!isOver(s.moves)) throw new Error("This game is not over yet.");
  s.moves = "";
  s.first = other(s.first);
  s.since = time;
});

export const ask = handler<{ asking: boolean }, State>(({ asking }, s) => {
  s.asking = asking;
});

/** Gives the seat of the sender back. In the middle of a game, this loses it. */
export const standUp = handler<void, State>((_, s, { issuer, time }) => {
  s.asking = false;
  const seat = s.seats.find((one) => one.by === issuer);
  if (seat !== undefined) vacate(s, seat, time);
});

/**
 * Frees the seat of somebody who does not come back. Anybody who has joined can
 * do this, but only after three days without a move, and in the middle of a game
 * only for the player whose turn it is.
 */
export const freeSeat = handler<{ side: Side }, State>(
  ({ side }, s, { issuer, time }) => {
    if (!s.people.some((p) => p.principal === issuer)) {
      throw new Error("Say who you are first.");
    }
    const seat = s.seats.find((one) => one.side === side);
    if (seat === undefined) return;
    if (time - s.since < PATIENCE) {
      throw new Error("Wait until nobody has moved for three days.");
    }
    if (
      s.seats.length === 2 && !isOver(s.moves) &&
      onTurn(s.moves, s.first) !== side
    ) {
      throw new Error("This player waits for the other one.");
    }
    vacate(s, seat, time);
  },
);
