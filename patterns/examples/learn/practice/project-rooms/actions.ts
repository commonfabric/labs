/** What the project stores, and how rooms come and go. */

import {
  type Default,
  handler,
  isUnavailable,
  type PerSession,
  type Wish,
} from "@commonfabric/pattern-language";

import { type Paint, readEuros } from "./paint.ts";
import { Room, type RoomRef } from "./room.tsx";

/** A strip on the paint card. */
export interface Strip {
  /** "" for a room that somebody brought. Its page knows the name. */
  name: string;

  paint: Paint;

  /** Whether the project leaves this room out at the moment. */
  out: boolean;
}

/** The page of a room, once it has one. */
export interface Page {
  strip: Strip;
  room: RoomRef;
}

/**
 * A job for a room that has no page yet. A new project cannot start with
 * instances, so its first jobs are rows here. The page gets copies, and from
 * then on only those count.
 */
export interface Idea {
  room: string;
  what: string;
  price: number;
  done: boolean;
}

export interface State {
  title: Default<string, "The house on Mill Lane">;
  budget: Default<number, 24000>;
  strips: Default<Strip[], [
    { name: "Kitchen"; paint: "sage"; out: false },
    { name: "Bathroom"; paint: "lagoon"; out: false },
    { name: "Living room"; paint: "clay"; out: false },
    { name: "Hall"; paint: "ochre"; out: false },
    { name: "Attic"; paint: "plum"; out: false },
  ]>;
  ideas: Default<Idea[], [
    { room: "Kitchen"; what: "Take out the old units"; price: 400; done: true },
    { room: "Kitchen"; what: "Move the sink"; price: 950; done: true },
    { room: "Kitchen"; what: "Oak worktop"; price: 1350; done: false },
    { room: "Kitchen"; what: "New units"; price: 5200; done: false },
    { room: "Bathroom"; what: "Stop the leak"; price: 280; done: true },
    { room: "Bathroom"; what: "Tiles by the shower"; price: 1700; done: false },
    { room: "Bathroom"; what: "Bigger window"; price: 1900; done: false },
    { room: "Living room"; what: "Sand the floor"; price: 1100; done: true },
    { room: "Living room"; what: "Sweep the chimney"; price: 120; done: true },
    {
      room: "Living room";
      what: "Two coats of paint";
      price: 260;
      done: false;
    },
    { room: "Hall"; what: "Wallpaper off"; price: 0; done: true },
    { room: "Hall"; what: "A lamp for the stairs"; price: 140; done: false },
    { room: "Attic"; what: "Insulate the roof"; price: 6800; done: false },
    { room: "Attic"; what: "Skylight"; price: 2100; done: false },
  ]>;
  pages: Default<Page[], []>;

  /** The strip that this tab has open. */
  open: PerSession<Strip | undefined>;

  /** The piece that the viewer chose under "Pieces for sharing" at home. */
  fromHome?: Wish<RoomRef, "home", "shareablePiece">;
}

export const turnTo = handler<{ strip: Strip }, State>(({ strip }, s) => {
  s.open = strip;
});

/** Makes the page of a room, with its first jobs on it. */
export const startPage = handler<{ strip: Strip }, State>(({ strip }, s) => {
  // Two people may press at once. The second then finds the page of the first.
  if (s.pages.some((page) => page.strip === strip)) return;
  const ideas = s.ideas.filter((idea) => idea.room === strip.name);
  const room: RoomRef = Room({
    name: strip.name,
    paint: strip.paint,
    jobs: ideas.map((idea) => ({
      what: idea.what,
      price: idea.price,
      state: idea.done ? "done" : "open",
    })),
  });
  s.pages.push({ strip, room });
});

/** Adds a room together with its empty page. */
export const addRoom = handler<{ name: string }, State>(({ name }, s) => {
  const text = name.trim().slice(0, 40);
  if (text === "") throw new Error("Which room is it?");
  if (s.strips.length >= 20) throw new Error("The card has 20 strips.");
  s.strips.push({ name: text, paint: "chalk", out: false });
  const strip = s.strips.at(-1);
  if (strip === undefined) return;
  const room: RoomRef = Room({ name: text });
  s.pages.push({ strip, room });
  s.open = strip;
});

/** Adds a room that exists. It can be in a space that others cannot open. */
export const bringRoom = handler<{ room: RoomRef }, State>(({ room }, s) => {
  const known = s.pages.find((page) => page.room === room);
  if (known !== undefined) {
    known.strip.out = false;
    return;
  }
  if (s.strips.length >= 20) throw new Error("The card has 20 strips.");
  s.strips.push({ name: "", paint: "chalk", out: false });
  const strip = s.strips.at(-1);
  if (strip !== undefined) s.pages.push({ strip, room });
});

/** The room keeps its page, its jobs and its place, so it can come back. */
export const leaveOut = handler<{ strip: Strip; out: boolean }, State>(
  ({ strip, out }) => {
    strip.out = out;
  },
);

export const setBudget = handler<{ text: string }, State>(({ text }, s) => {
  const budget = readEuros(text);
  if (budget === undefined) {
    throw new Error("Write whole euros, such as 24,000.");
  }
  s.budget = budget;
});

/** What a strip shows. `closed` is a room that this viewer cannot read. */
export type Look = {
  name: string;
  paint: Paint;
  cost: number;
  paid: number;
  jobCount: number;
  doneCount: number;
  closed: boolean;
};

/**
 * Reads a strip from its page, or from the ideas while it has none. Ask
 * `isUnavailable` first: somebody may have removed the page, or it may be in a
 * space that the viewer cannot open.
 */
export function lookOf(
  strip: Strip,
  room: RoomRef | undefined,
  ideas: readonly Idea[],
): Look {
  const { name, paint } = strip;
  if (room === undefined) {
    let cost = 0;
    let paid = 0;
    let jobCount = 0;
    let doneCount = 0;
    for (const idea of ideas) {
      if (idea.room !== name) continue;
      cost += idea.price;
      jobCount++;
      if (idea.done) {
        paid += idea.price;
        doneCount++;
      }
    }
    return { name, paint, cost, paid, jobCount, doneCount, closed: false };
  }
  if (isUnavailable(room.cost)) {
    return {
      name: name === "" ? "Closed room" : name,
      paint,
      cost: 0,
      paid: 0,
      jobCount: 0,
      doneCount: 0,
      closed: true,
    };
  }
  return {
    name: room.name,
    paint: room.paint,
    cost: room.cost,
    paid: room.paid,
    jobCount: room.jobCount,
    doneCount: room.doneCount,
    closed: false,
  };
}
