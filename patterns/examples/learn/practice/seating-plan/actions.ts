/** What the page stores, and what somebody who may write can do with it. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";

import {
  type Apart,
  freeChairs,
  type Guest,
  MAX_CHAIRS,
  MAX_GUESTS,
  MAX_PAIRS,
  MAX_TABLES,
  MIN_CHAIRS,
  type StartingGuests,
  type StartingPairs,
  type StartingTables,
  type Table,
} from "./plan.ts";

export interface State {
  party: Default<string, "Rosa turns eighty">;
  tables: Default<Table[], StartingTables>;
  guests: Default<Guest[], StartingGuests>;
  apart: Default<Apart[], StartingPairs>;

  /** The card that this tab has picked up, or 0. */
  held: PerSession<Default<number, 0>>;

  /** The card that this tab has chosen under "Should not sit beside". */
  other: PerSession<Default<string, "">>;

  /** Whether this tab shows the controls for the tables. */
  arranging: PerSession<Default<boolean, false>>;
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
  if (mover === undefined || !mover.coming) {
    throw new Error("This guest does not come any more.");
  }
  if (table === undefined || e.chair < 1 || e.chair > table.chairs) {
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

/** Puts a guest on the first free chair of a table. */
export const joinTable = handler<{ table: number; held: number }, State>(
  (e, s) => {
    const guest = s.guests.find((one) => one.card === e.held);
    const table = s.tables.find((one) => one.number === e.table);
    if (guest === undefined || !guest.coming) {
      throw new Error("This guest does not come any more.");
    }
    if (table === undefined) throw new Error("This table is gone.");
    if (guest.table === e.table) return;
    const chair = freeChairs(table, s.guests).at(0);
    if (chair === undefined) throw new Error("This table is full.");
    guest.table = e.table;
    guest.chair = chair;
    s.held = 0;
  },
);

/** Picks up a card in the tray, or with 0 lets go of it. */
export const hold = handler<{ card: number }, State>(({ card }, s) => {
  s.held = card;
  s.other = "";
});

export const standUp = handler<{ guest: Guest }, State>(({ guest }) => {
  guest.table = 0;
  guest.chair = 0;
});

/** A guest who cannot come keeps the card, in case that changes. */
export const setComing = handler<{ guest: Guest; coming: boolean }, State>(
  ({ guest, coming }, s) => {
    guest.coming = coming;
    if (!coming) {
      guest.table = 0;
      guest.chair = 0;
      s.held = 0;
    }
  },
);

/** Adds one guest, or several with commas between them. */
export const invite = handler<{ names: string }, State>(({ names }, s) => {
  const typed = names.split(",").map((name) => name.trim())
    .filter((name) => name !== "");
  if (typed.length === 0) throw new Error("Who comes?");
  if (typed.some((name) => name.length > 60)) {
    throw new Error("A place card has room for 60 letters.");
  }
  if (s.guests.length + typed.length > MAX_GUESTS) {
    throw new Error("The plan has room for 100 guests.");
  }
  let card = 0;
  for (const guest of s.guests) card = Math.max(card, guest.card);
  for (const name of typed) {
    card++;
    s.guests.push({ card, name, table: 0, chair: 0, coming: true });
  }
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
    const known = s.apart.some((pair) =>
      (pair.a === a && pair.b === b) || (pair.a === b && pair.b === a)
    );
    if (!known) {
      if (s.apart.length >= MAX_PAIRS) {
        throw new Error("The plan has room for 60 pairs.");
      }
      s.apart.push({ a, b });
    }
    s.other = "";
  },
);

export const makePeace = handler<{ pair: Apart }, State>(({ pair }, s) => {
  s.apart.remove(pair);
});

export const arrange = handler<{ arranging: boolean }, State>((e, s) => {
  s.arranging = e.arranging;
});

export const nameParty = handler<{ name: string }, State>(({ name }, s) => {
  const text = name.trim().slice(0, 80);
  if (text === "") throw new Error("What do you celebrate?");
  s.party = text;
});

export const addTable = handler<{ name: string }, State>(({ name }, s) => {
  const text = name.trim().slice(0, 40);
  if (text === "") throw new Error("Where does the table stand?");
  if (s.tables.length >= MAX_TABLES) {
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
      table.chairs = Math.min(MAX_CHAIRS, table.chairs + 1);
      return;
    }
    if (table.chairs <= MIN_CHAIRS) return;
    // The last one, so that + and − after each other change nothing.
    const chair = freeChairs(table, s.guests).at(-1);
    if (chair === undefined) throw new Error("Somebody sits on every chair.");
    // The others close the gap and stay in their order.
    for (const guest of s.guests) {
      if (guest.table === table.number && guest.chair > chair) {
        guest.chair -= 1;
      }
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
