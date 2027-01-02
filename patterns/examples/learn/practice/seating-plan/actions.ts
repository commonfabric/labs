/** What the page stores, and what somebody who may write can do with it. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";

import type {
  Apart,
  Guest,
  StartingGuests,
  StartingPairs,
  StartingTables,
  Table,
} from "./plan.ts";

export interface State {
  party: Default<string, "Rosa turns eighty">;
  tables: Default<Table[], StartingTables>;
  guests: Default<Guest[], StartingGuests>;
  apart: Default<Apart[], StartingPairs>;

  /** The number for the next card. It only grows, so no number comes back. */
  nextCard: Default<number, 21>;

  /** The card that this tab has picked up, or 0. */
  held: PerSession<Default<number, 0>>;

  /** The card that this tab has chosen under "Should not sit beside". */
  other: PerSession<Default<string, "">>;
}

/** A press on a chair, with what the page showed at that moment. */
export interface ChairPress {
  table: number;
  chair: number;

  /** The card on the chair, or 0 for a free one. */
  guest: number;

  /** The card that the person held, or 0. */
  held: number;
}

/**
 * Picks up the card on a chair, or puts the held card there. If somebody sits
 * on the chair, the two change places.
 *
 * Two people can move the same guest at once. Each move replaces the one place
 * that the guest has, so the later move counts.
 */
export const pressChair = handler<ChairPress, State>((e, s) => {
  if (e.held === 0 || e.held === e.guest) {
    s.held = e.held === 0 ? e.guest : 0;
    s.other = "";
    return;
  }
  const mover = s.guests.find((guest) => guest.card === e.held);
  const table = s.tables.find((one) => one.number === e.table);
  if (mover === undefined) {
    throw new Error("This guest does not come any more.");
  }
  // A program can send any number, and nobody would see a guest on chair 6.5.
  if (
    table === undefined || !Number.isInteger(e.chair) || e.chair < 1 ||
    e.chair > table.chairs
  ) {
    throw new Error("This chair has been taken away.");
  }
  // The second of two quick presses finds the guest here already.
  if (mover.table === e.table && mover.chair === e.chair) return;
  const sitting = s.guests.find((guest) =>
    guest.table === e.table && guest.chair === e.chair
  );
  if ((sitting?.card ?? 0) !== e.guest) {
    throw new Error("Somebody else has just changed this chair.");
  }
  if (sitting !== undefined) {
    sitting.table = mover.table;
    sitting.chair = mover.chair;
  }
  mover.table = e.table;
  mover.chair = e.chair;
  s.held = 0;
});

/** Picks up a card in the tray, or with 0 lets go of it. */
export const hold = handler<{ card: number }, State>(({ card }, s) => {
  s.held = card;
  s.other = "";
});

export const standUp = handler<{ guest: Guest }, State>(({ guest }) => {
  guest.table = 0;
  guest.chair = 0;
});

/** Adds one guest, or several with commas between them. */
export const invite = handler<{ names: string }, State>(({ names }, s) => {
  const typed = names.split(",").map((name) => name.trim())
    .filter((name) => name !== "");
  if (typed.length === 0) throw new Error("Who comes?");
  if (typed.some((name) => name.length > 60)) {
    throw new Error("A place card has room for 60 letters.");
  }
  if (s.guests.length + typed.length > 100) {
    throw new Error("The plan has room for 100 guests.");
  }
  for (const name of typed) {
    s.guests.push({ card: s.nextCard, name, table: 0, chair: 0 });
    s.nextCard += 1;
  }
});

/** Takes a guest off the list, together with the pairs that name them. */
export const cancel = handler<{ guest: Guest }, State>(({ guest }, s) => {
  const { card } = guest;
  const pairs = s.apart.filter((pair) => pair.a === card || pair.b === card);
  for (const pair of pairs) s.apart.remove(pair);
  s.guests.remove(guest);
  s.held = 0;
});

export const rename = handler<{ guest: Guest; name: string }, State>((e) => {
  const name = e.name.trim();
  if (name === "") throw new Error("A place card needs a name.");
  if (name.length > 60) {
    throw new Error("A place card has room for 60 letters.");
  }
  e.guest.name = name;
});

export const choose = handler<{ value: string }, State>(({ value }, s) => {
  s.other = value;
});

export const keepApart = handler<{ guest: Guest; other: string }, State>(
  (e, s) => {
    const a = e.guest.card;
    const b = Number(e.other);
    if (a === b || !s.guests.some((guest) => guest.card === b)) {
      throw new Error("Choose another guest.");
    }
    s.other = "";
    const known = s.apart.some((pair) =>
      (pair.a === a && pair.b === b) || (pair.a === b && pair.b === a)
    );
    if (known) return;
    if (s.apart.length >= 60) {
      throw new Error("The plan has room for 60 pairs.");
    }
    s.apart.push({ a, b });
  },
);

/**
 * Forgets a pair and lets go of the card. The page offers this only for pairs
 * with the held card, so a second quick press cannot hit the pair that moves up.
 */
export const makePeace = handler<{ pair: Apart }, State>(({ pair }, s) => {
  s.apart.remove(pair);
  s.held = 0;
});

export const nameParty = handler<{ name: string }, State>(({ name }, s) => {
  const text = name.trim().slice(0, 80);
  if (text === "") throw new Error("What do you celebrate?");
  s.party = text;
});

export const addTable = handler<{ name: string }, State>(({ name }, s) => {
  const text = name.trim().slice(0, 40);
  if (text === "") throw new Error("Where does the table stand?");
  if (s.tables.length >= 12) {
    throw new Error("The plan has room for 12 tables.");
  }
  let number = 1;
  for (const table of s.tables) number = Math.max(number, table.number + 1);
  s.tables.push({ number, name: text, chairs: 8 });
});

/** Takes the change and not the new number, so that quick presses all count. */
export const changeChairs = handler<{ table: Table; by: number }, State>(
  ({ table, by }, s) => {
    if (by > 0) {
      table.chairs = Math.min(10, table.chairs + 1);
      return;
    }
    if (by === 0 || table.chairs <= 2) return;
    // Whoever sits on the last chair waits for another one in the tray.
    const last = s.guests.find((guest) =>
      guest.table === table.number && guest.chair === table.chairs
    );
    if (last !== undefined) {
      last.table = 0;
      last.chair = 0;
    }
    table.chairs -= 1;
  },
);

export const removeTable = handler<{ table: Table }, State>(
  ({ table }, s) => {
    if (s.guests.some((guest) => guest.table === table.number)) {
      throw new Error("Somebody sits at this table.");
    }
    s.tables.remove(table);
  },
);
