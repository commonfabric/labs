/** The boxes of a move, what is in them, and the handlers that change both. */

import { type Default, handler } from "@commonfabric/pattern-language";

export interface Box {
  /** The number that is written on the box. */
  number: number;

  /** The room that it goes to. */
  room: string;
}

export interface Thing {
  name: string;

  /**
   * The number of its box. A starting row cannot refer to another row, and the
   * number is on the box anyway.
   */
  box: number;
}

export interface State {
  boxes: Default<Box[], [
    { number: 1; room: "Kitchen" },
    { number: 2; room: "Kitchen" },
    { number: 3; room: "Study" },
    { number: 4; room: "Bedroom" },
  ]>;
  things: Default<Thing[], [
    { name: "Kettle"; box: 1 },
    { name: "Two mugs and the good knife"; box: 1 },
    { name: "Coffee, filters"; box: 1 },
    { name: "Soup plates"; box: 2 },
    { name: "Cast-iron pan"; box: 2 },
    { name: "Desk lamp"; box: 3 },
    { name: "Folder with the contracts"; box: 3 },
  ]>;
}

function checked(text: string): string {
  const short = text.trim();
  if (short === "") throw new Error("Write something first.");
  if (short.length > 100) throw new Error("Use at most 100 characters.");
  return short;
}

/** The new box gets the next number. */
export const addBox = handler<{ room: string }, State>((e, s) => {
  const room = checked(e.room);
  const last = s.boxes.reduce((most, box) => Math.max(most, box.number), 0);
  s.boxes.push({ number: last + 1, room });
});

/** Somebody else may have folded the box a moment ago. */
export const put = handler<{ box: Box; name: string }, State>((e, s) => {
  if (!s.boxes.includes(e.box)) throw new Error("This box is gone.");
  s.things.push({ name: checked(e.name), box: e.box.number });
});

export const takeOut = handler<{ thing: Thing }, State>(({ thing }, s) => {
  s.things.remove(thing);
});

/** A box with something in it stays, so that nothing gets lost with it. */
export const fold = handler<{ box: Box }, State>(({ box }, s) => {
  const number = box.number;
  if (s.things.some((thing) => thing.box === number)) {
    throw new Error("There is something in this box.");
  }
  s.boxes.remove(box);
});
