/** Everything people do in the room. */

import {
  type AdmitsSender,
  type BlobRef,
  handler,
  type PatternState,
  type Principal,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import { clamp, lookAcross, lookUp, rounded, zoomed } from "./camera.ts";
import { known, nameIn } from "./people.ts";
import type {
  BakerPhoto,
  BakerPin,
  SharedPhoto,
  SharedPin,
  State,
} from "./schemas.ts";
import { middleOf } from "./stations.ts";

/** The cards. `State.front` stores the number of one of them. */
export const ROOM = 0;
export const PIN = 1;
export const BAKER = 2;
export const SHARED = 3;
export const BOARD = 4;
export const LEAVE = 5;

/** The numbers stored in `State.bakerStep` and `State.sharedStep`: what
 * someone is doing with the pin on the card. */
export const LOOK = 0;
export const DOUBT = 1;
export const FIX = 2;
export const MOVE = 3;

/** Seconds in a day. The time of an event is in seconds. */
const DAY = 86_400;

/** Longest text that a pin, a note or the whiteboard keeps. */
const LONGEST = 280;

/** A new pin as its author sends it. */
type Draft = { x: number; y: number; text: string };

/** Files from the file button. */
type Batch = { files: { name: string; file: BlobRef }[] };

/** Returns the name in the sender's own profile. Nobody types or picks one. */
function nameOf(
  s: PatternState<Pick<State, "people" | "profile">>,
  who: Principal,
): string {
  const job = s.people.find((one) => one.principal === who)?.job ?? "";
  return known(nameIn(s.profile, who), job);
}

/** Throws unless a baker acts. */
function bakerOnly(s: PatternState<Pick<State, "bakers">>, who: Principal) {
  if (!s.bakers.includes(who)) throw new Error("Only bakers can do this.");
}

/** Throws unless someone who works in or for the bakery acts. */
function workerOnly(
  s: PatternState<Pick<State, "bakers" | "repairers">>,
  who: Principal,
) {
  if (!s.bakers.includes(who) && !s.repairers.includes(who)) {
    throw new Error("Only people who work here can do this.");
  }
}

/** Returns trimmed text of a sensible length, or throws when there is none. */
function said(words: string): string {
  const text = words.trim().slice(0, LONGEST);
  if (text === "") throw new Error("Write a few words first.");
  return text;
}

/** Returns a pin that nobody has checked since it was written. */
function freshPin(
  x: number,
  y: number,
  text: string,
  by: string,
  author: Principal,
  at: number,
) {
  return {
    x: clamp(x),
    y: clamp(y),
    text,
    by,
    author,
    at,
    confirmations: 0,
    confirmedBy: by,
    confirmedAt: at,
    doubt: "",
    doubtedBy: "",
    fixedAt: 0,
    changedAt: at,
    changedBy: author,
  };
}

// ---------------------------------------------------------------------------
// Looking around. These change only the person's own tab. Each writes to
// one group of fields, for the reason that `State` gives.
//
// The browser runs these events itself. It does not hold the lists of people
// who work here or the profile, and it cannot run a handler whose state
// contains an input that it does not hold. So these handlers take only the
// fields that they use.
//
// The other events also change what others see. They read who works here, so
// they run on the server, and the tab keeps only one thing that such an event
// does to its fields: the last one may go back to its declared default. So
// those events end with at most one such assignment, and an event here clears
// a form when it opens it.
// ---------------------------------------------------------------------------

/** Where the tab stands in the room. */
type View = Pick<State, "alongX" | "alongY" | "zoom" | "glides">;

/** The baker's pin on the card. */
type OnBaker = Pick<
  State,
  "openBaker" | "bakerStep" | "bakerWords" | "bakerAt" | "turn" | "sharedCount"
>;

/** The shared pin on the card. */
type OnShared = Pick<
  State,
  | "openShared"
  | "sharedStep"
  | "sharedWords"
  | "sharedAt"
  | "sharedCount"
  | "turn"
>;

/** Which card is open, and what is being written for a new pin. */
type Card = Pick<
  State,
  "front" | "turn" | "closedAt" | "words" | "draftX" | "draftY" | "asksAgain"
>;

/** Shows a card with an empty form. */
function turnTo(s: PatternState<Card>, card: number) {
  s.words = "";
  s.front = card;
  s.asksAgain = false;
  s.turn = s.turn + 1;
  s.closedAt = s.turn;
}

/** Shows the card for a new pin and keeps what is already written on it. */
function keepPlacing(s: PatternState<Card>) {
  if (s.front !== PIN) s.words = "";
  s.front = PIN;
  s.asksAgain = false;
  s.turn = s.turn + 1;
}

/** Turns the picture so that a point is in view. */
function look(s: PatternState<View>, x: number, y: number) {
  const zoom = Math.max(1, s.zoom);
  s.glides = true;
  s.zoom = zoom;
  s.alongX = lookAcross(x, zoom);
  s.alongY = lookUp(y, zoom);
}

/** Stands in front of a point in the picture. */
export const standAt = handler<AdmitsSender<{ x: number; y: number }>, View>(
  ({ x, y }, s) => {
    look(s, x, y);
  },
);

/** Walks to a place on the strip, counted from the left. */
export const walkTo = handler<AdmitsSender<{ to: number }>, View>(
  ({ to }, s) => {
    look(s, middleOf(to), 0.54);
  },
);

/** Follows a finger that moves the picture. */
export const drag = handler<AdmitsSender<{ x: number; y: number }>, View>(
  ({ x, y }, s) => {
    s.glides = false;
    s.alongX = clamp(rounded(s.alongX + x));
    s.alongY = clamp(rounded(s.alongY + y));
  },
);

/** Steps closer or further away, as two fingers or the mouse wheel say. */
export const zoomBy = handler<AdmitsSender<{ by: number }>, View>(
  ({ by }, s) => {
    s.glides = true;
    s.zoom = zoomed(s.zoom, by);
  },
);

/** Takes one step closer. */
export const stepCloser = handler<AdmitsSender<void>, View>((_, s) => {
  s.glides = true;
  s.zoom = zoomed(s.zoom, 1);
});

/** Takes one step back. */
export const stepBack = handler<AdmitsSender<void>, View>((_, s) => {
  s.glides = true;
  s.zoom = zoomed(s.zoom, -1);
});

/** Turns a count into a fraction of a turn. */
const PART = 0.000001;

/** Puts a baker's pin on the card, to look at it or to take one step. */
export const openBakerPin = handler<{ pin: BakerPin; step: number }, OnBaker>(
  ({ pin, step }, s) => {
    s.openBaker = pin;
    s.bakerStep = step;
    s.bakerWords = "";
    s.bakerAt = s.turn + (s.sharedCount + 0.5) * PART;
  },
);

/** Puts a shared pin on the card, to look at it or to take one step. */
export const openSharedPin = handler<
  { pin: SharedPin; step: number },
  OnShared
>(
  ({ pin, step }, s) => {
    s.openShared = pin;
    s.sharedStep = step;
    s.sharedWords = "";
    s.sharedCount = s.sharedCount + 1;
    s.sharedAt = s.turn + s.sharedCount * PART;
  },
);

/** Returns the card to show: `front`, or a pin that was opened after `turn`
 * began. */
export function cardAt(
  front: number,
  turn: number,
  bakerAt: number,
  sharedAt: number,
): number {
  if (Math.max(bakerAt, sharedAt) < turn) return front;
  return bakerAt > sharedAt ? BAKER : SHARED;
}

/** Puts every card away. */
export const closeCard = handler<void, Card>((_, s) => {
  turnTo(s, ROOM);
});

/** Shows the card for a new pin. */
export const startPin = handler<void, Card>((_, s) => {
  turnTo(s, PIN);
});

/** Hands the presses on the picture over to the clear sheet. */
export const sheetReady = handler<void, Pick<State, "feels">>((_, s) => {
  s.feels = true;
});

/**
 * Takes a press from the time before the sheet has loaded. Nobody knows where
 * it was, so the page asks for it again. It hands over to the sheet too: a tab
 * that lost its connection forgets that the sheet has loaded.
 */
export const pressEarly = handler<void, Pick<State, "feels" | "asksAgain">>(
  (_, s) => {
    s.feels = true;
    s.asksAgain = true;
  },
);

/** Shows the whiteboard. */
export const readBoard = handler<void, Card>((_, s) => {
  turnTo(s, BOARD);
});

/** Shows the card for the end of a shift. */
export const startLeaving = handler<void, Card>((_, s) => {
  turnTo(s, LEAVE);
});

/** Keeps what is being written for a new pin or the whiteboard. */
export const write = handler<{ value: string }, Card>(({ value }, s) => {
  s.words = value;
});

/** Keeps what is being written about a baker's pin. */
export const writeBaker = handler<{ value: string }, OnBaker>(
  ({ value }, s) => {
    s.bakerWords = value;
  },
);

/** Keeps what is being written about a shared pin. */
export const writeShared = handler<{ value: string }, OnShared>(
  ({ value }, s) => {
    s.sharedWords = value;
  },
);

/** Marks the pressed place, for a new pin or for the pin that is moving. */
export const press = handler<{ x: number; y: number }, Card>(
  ({ x, y }, s) => {
    s.draftX = clamp(x);
    s.draftY = clamp(y);
    keepPlacing(s);
  },
);

/** Moves the marked place left or right with a slider from 0 to 100. */
export const slideAcross = handler<{ value: string }, Card>(
  ({ value }, s) => {
    s.draftX = clamp(Number(value) / 100);
    keepPlacing(s);
  },
);

/** Moves the marked place up or down with a slider from 0 to 100. */
export const slideDown = handler<{ value: string }, Card>(
  ({ value }, s) => {
    s.draftY = clamp(Number(value) / 100);
    keepPlacing(s);
  },
);

/** Keeps the new pin among the bakers. */
export const onlyBakers = handler<void, Pick<State, "draftShared">>((_, s) => {
  s.draftShared = false;
});

/** Lets the repair person read the new pin too. */
export const repairToo = handler<void, Pick<State, "draftShared">>((_, s) => {
  s.draftShared = true;
});

/** Puts the new pin at the marked place. */
export const pinHere = handler<void, State>((_, s, { issuer, time }) => {
  workerOnly(s, issuer);
  const by = nameOf(s, issuer);
  const pin = freshPin(s.draftX, s.draftY, said(s.words), by, issuer, time);
  if (s.bakers.includes(issuer) && !s.draftShared) {
    s.bakerPins.push(pin);
  } else {
    s.sharedPins.push(pin);
  }
  s.front = ROOM;
});

// ---------------------------------------------------------------------------
// Pins that only bakers read
// ---------------------------------------------------------------------------

/** Puts a pin where the picture was pressed. */
export const addBakerPin = handler<Draft, State>(
  ({ x, y, text }, s, { issuer, time }) => {
    bakerOnly(s, issuer);
    const by = nameOf(s, issuer);
    s.bakerPins.push(
      freshPin(x, y, said(text), by, issuer, time),
    );
  },
);

/** Says that a pin is still true. */
export const confirmBakerPin = handler<{ pin: BakerPin }, State>(
  ({ pin }, s, { issuer, time }) => {
    bakerOnly(s, issuer);
    const who = nameOf(s, issuer);
    pin.confirmations = pin.confirmations + 1;
    pin.confirmedBy = who;
    pin.confirmedAt = time;
    if (pin.doubt !== "") {
      pin.changedAt = time;
      pin.changedBy = issuer;
    }
    pin.doubt = "";
    s.bakerNotes.push({
      pin,
      who,
      author: issuer,
      did: "found it true",
      words: "",
      at: time,
    });
  },
);

/** Says why a pin may no longer be true. */
export const doubtBakerPin = handler<
  { pin: BakerPin; text: string },
  State
>(
  ({ pin, text }, s, { issuer, time }) => {
    bakerOnly(s, issuer);
    const who = nameOf(s, issuer);
    const words = said(text);
    pin.doubt = words;
    pin.doubtedBy = who;
    pin.changedAt = time;
    pin.changedBy = issuer;
    s.bakerNotes.push({
      pin,
      who,
      author: issuer,
      did: "is not sure",
      words,
      at: time,
    });
    s.bakerStep = LOOK;
  },
);

/** Keeps a photo until its taker closes a pin with it. */
export const takeBakerPhoto = handler<Batch, State>(
  ({ files }, s, { issuer }) => {
    bakerOnly(s, issuer);
    for (const one of files) {
      s.bakerPhotos.push({ by: issuer, name: one.name, file: one.file });
    }
  },
);

/** Returns whether a photo belongs on the card: it shows the repair of the pin,
 * or this person just took it to close the pin with. */
export function bakerShows(
  photo: BakerPhoto,
  open: BakerPin | undefined,
  step: number,
  who: Principal,
): boolean {
  if (open === undefined) return false;
  if (photo.pin === undefined) return step === FIX && photo.by === who;
  return photo.pin === open;
}

/** Closes a pin with the photos that this person just took. */
export const fixBakerPin = handler<
  { pin: BakerPin; text: string },
  State
>(
  ({ pin, text }, s, { issuer, time }) => {
    bakerOnly(s, issuer);
    const who = nameOf(s, issuer);
    const words = said(text);
    let shown = 0;
    for (const photo of s.bakerPhotos) {
      if (photo.pin === undefined && photo.by === issuer) {
        photo.pin = pin;
        shown = shown + 1;
      }
    }
    if (shown === 0) throw new Error("Add a photo of the repair first.");
    pin.fixedAt = time;
    pin.changedAt = time;
    pin.changedBy = issuer;
    pin.doubt = "";
    s.bakerNotes.push({
      pin,
      who,
      author: issuer,
      did: "fixed it",
      words,
      at: time,
    });
    s.bakerStep = LOOK;
  },
);

/** Opens a closed pin again. */
export const reopenBakerPin = handler<{ pin: BakerPin }, State>(
  ({ pin }, s, { issuer, time }) => {
    bakerOnly(s, issuer);
    const who = nameOf(s, issuer);
    pin.fixedAt = 0;
    pin.changedAt = time;
    pin.changedBy = issuer;
    pin.confirmedAt = time;
    pin.confirmedBy = who;
    s.bakerNotes.push({
      pin,
      who,
      author: issuer,
      did: "says it is back",
      words: "",
      at: time,
    });
  },
);

/** Moves a pin to the marked place. */
export const moveBakerPin = handler<
  { pin: BakerPin; x: number; y: number },
  State
>(
  ({ pin, x, y }, s, { issuer }) => {
    bakerOnly(s, issuer);
    pin.x = clamp(x);
    pin.y = clamp(y);
  },
);

/** Takes down a pin that this person wrote. */
export const removeBakerPin = handler<{ pin: BakerPin }, State>(
  ({ pin }, s, { issuer }) => {
    if (pin.author !== issuer) throw new Error("Only its author can do this.");
    for (const note of s.bakerNotes) {
      if (note.pin === pin) s.bakerNotes.remove(note);
    }
    for (const photo of s.bakerPhotos) {
      if (photo.pin === pin) s.bakerPhotos.remove(photo);
    }
    s.bakerPins.remove(pin);
    s.bakerAt = 0;
  },
);

// ---------------------------------------------------------------------------
// Pins that the repair person reads too. A pin's label belongs to its list, so
// these repeat the handlers above for the other list.
// ---------------------------------------------------------------------------

/** Puts a pin where the picture was pressed. */
export const addSharedPin = handler<Draft, State>(
  ({ x, y, text }, s, { issuer, time }) => {
    workerOnly(s, issuer);
    const by = nameOf(s, issuer);
    s.sharedPins.push(
      freshPin(x, y, said(text), by, issuer, time),
    );
  },
);

/** Says that a pin is still true. */
export const confirmSharedPin = handler<{ pin: SharedPin }, State>(
  ({ pin }, s, { issuer, time }) => {
    workerOnly(s, issuer);
    const who = nameOf(s, issuer);
    pin.confirmations = pin.confirmations + 1;
    pin.confirmedBy = who;
    pin.confirmedAt = time;
    if (pin.doubt !== "") {
      pin.changedAt = time;
      pin.changedBy = issuer;
    }
    pin.doubt = "";
    s.sharedNotes.push({
      pin,
      who,
      author: issuer,
      did: "found it true",
      words: "",
      at: time,
    });
  },
);

/** Says why a pin may no longer be true. */
export const doubtSharedPin = handler<
  { pin: SharedPin; text: string },
  State
>(
  ({ pin, text }, s, { issuer, time }) => {
    workerOnly(s, issuer);
    const who = nameOf(s, issuer);
    const words = said(text);
    pin.doubt = words;
    pin.doubtedBy = who;
    pin.changedAt = time;
    pin.changedBy = issuer;
    s.sharedNotes.push({
      pin,
      who,
      author: issuer,
      did: "is not sure",
      words,
      at: time,
    });
    s.sharedStep = LOOK;
  },
);

/** Keeps a photo until its taker closes a pin with it. */
export const takeSharedPhoto = handler<Batch, State>(
  ({ files }, s, { issuer }) => {
    workerOnly(s, issuer);
    for (const one of files) {
      s.sharedPhotos.push({ by: issuer, name: one.name, file: one.file });
    }
  },
);

/** Returns the same as `bakerShows` for a shared pin. */
export function sharedShows(
  photo: SharedPhoto,
  open: SharedPin | undefined,
  step: number,
  who: Principal,
): boolean {
  if (open === undefined) return false;
  if (photo.pin === undefined) return step === FIX && photo.by === who;
  return photo.pin === open;
}

/** Closes a pin with the photos that this person just took. */
export const fixSharedPin = handler<
  { pin: SharedPin; text: string },
  State
>(
  ({ pin, text }, s, { issuer, time }) => {
    workerOnly(s, issuer);
    const who = nameOf(s, issuer);
    const words = said(text);
    let shown = 0;
    for (const photo of s.sharedPhotos) {
      if (photo.pin === undefined && photo.by === issuer) {
        photo.pin = pin;
        shown = shown + 1;
      }
    }
    if (shown === 0) throw new Error("Add a photo of the repair first.");
    pin.fixedAt = time;
    pin.changedAt = time;
    pin.changedBy = issuer;
    pin.doubt = "";
    s.sharedNotes.push({
      pin,
      who,
      author: issuer,
      did: "fixed it",
      words,
      at: time,
    });
    s.sharedStep = LOOK;
  },
);

/** Opens a closed pin again. */
export const reopenSharedPin = handler<{ pin: SharedPin }, State>(
  ({ pin }, s, { issuer, time }) => {
    workerOnly(s, issuer);
    const who = nameOf(s, issuer);
    pin.fixedAt = 0;
    pin.changedAt = time;
    pin.changedBy = issuer;
    pin.confirmedAt = time;
    pin.confirmedBy = who;
    s.sharedNotes.push({
      pin,
      who,
      author: issuer,
      did: "says it is back",
      words: "",
      at: time,
    });
  },
);

/** Moves a pin to the marked place. */
export const moveSharedPin = handler<
  { pin: SharedPin; x: number; y: number },
  State
>(
  ({ pin, x, y }, s, { issuer }) => {
    workerOnly(s, issuer);
    pin.x = clamp(x);
    pin.y = clamp(y);
  },
);

/** Takes down a pin that this person wrote. */
export const removeSharedPin = handler<{ pin: SharedPin }, State>(
  ({ pin }, s, { issuer }) => {
    if (pin.author !== issuer) throw new Error("Only its author can do this.");
    for (const note of s.sharedNotes) {
      if (note.pin === pin) s.sharedNotes.remove(note);
    }
    for (const photo of s.sharedPhotos) {
      if (photo.pin === pin) s.sharedPhotos.remove(photo);
    }
    s.sharedPins.remove(pin);
    s.sharedAt = 0;
  },
);

// ---------------------------------------------------------------------------
// The shift and the room
// ---------------------------------------------------------------------------

/** Ends a shift with a line on the whiteboard. */
export const leaveWithLine = handler<{ text: string }, State>(
  ({ text }, s, { issuer, time }) => {
    bakerOnly(s, issuer);
    const by = nameOf(s, issuer);
    s.whiteboard.push({ text: said(text), by, author: issuer, at: time });
    s.leftAt = time;
  },
);

/** Ends a shift with the line that this person wrote on the card. */
export const signOff = handler<void, State>((_, s, { issuer, time }) => {
  bakerOnly(s, issuer);
  const by = nameOf(s, issuer);
  s.whiteboard.push({ text: said(s.words), by, author: issuer, at: time });
  s.leftAt = time;
  s.front = ROOM;
});

/** Ends a shift. Later changes count as new for this person. */
export const leave = handler<void, State>((_, s, { issuer, time }) => {
  workerOnly(s, issuer);
  s.leftAt = time;
  s.front = ROOM;
});

/** Gives a visitor a place in the room, to look around. */
export const comeIn = handler<void, Pick<State, "people">>(
  (_, s, { issuer }) => {
    if (s.people.some((one) => one.principal === issuer)) return;
    s.people.push({ principal: issuer, job: "" });
  },
);

/** Writes down who works when. The names come from the people's profiles. */
export const giveJob = handler<
  RequiresOwner<{ who: Principal; job: string }>,
  Pick<State, "people">
>(({ who, job }, s) => {
  const one = s.people.find((one) => one.principal === who);
  if (one === undefined) {
    s.people.push({ principal: who, job });
  } else {
    one.job = job;
  }
});

/** Hangs a photo of the real room over the drawing, for everyone. */
export const hangRoomPhoto = handler<Batch, State>(
  ({ files }, s, { issuer }) => {
    bakerOnly(s, issuer);
    for (const old of s.roomPhotos) s.roomPhotos.remove(old);
    for (const one of files) s.roomPhotos.push({ file: one.file });
  },
);

/** Shows the drawing again. */
export const showDrawing = handler<void, State>((_, s, { issuer }) => {
  bakerOnly(s, issuer);
  for (const one of s.roomPhotos) s.roomPhotos.remove(one);
});

/** A pin with a history. Ages are in days before the room is furnished. */
type OldPin = {
  x: number;
  y: number;
  text: string;
  by: string;
  days: number;
  confirmations: number;
  confirmedBy: string;
  confirmedDays: number;
  doubt: string;
  doubtedBy: string;
  changedDays: number;
  notes: { who: string; did: string; words: string; days: number }[];
};

/** Returns the pin that `one` describes, with days turned into times. */
function oldRow(one: OldPin, now: number) {
  return {
    x: clamp(one.x),
    y: clamp(one.y),
    text: one.text,
    by: one.by,
    at: now - one.days * DAY,
    confirmations: one.confirmations,
    confirmedBy: one.confirmedBy,
    confirmedAt: now - one.confirmedDays * DAY,
    doubt: one.doubt,
    doubtedBy: one.doubtedBy,
    fixedAt: 0,
    changedAt: now - one.changedDays * DAY,
  };
}

/**
 * Fills an empty room with pins that everyone who works here can read. The
 * pins arrive with the event, because every browser that opens this pattern
 * receives all the text in its source. The bakers' own pins need an event of
 * their own: one that has read a private pin may not write what others can
 * read.
 */
export const furnishShared = handler<
  RequiresOwner<{ pins: OldPin[] }>,
  State
>(({ pins }, s, { time }) => {
  if (s.sharedPins.length > 0) throw new Error("The room already has pins.");
  for (const one of pins) {
    s.sharedPins.push(oldRow(one, time));
    const pin = s.sharedPins.at(-1);
    if (pin !== undefined) {
      for (const note of one.notes) {
        const at = time - note.days * DAY;
        const { who, did, words } = note;
        s.sharedNotes.push({ pin, who, did, words, at });
      }
    }
  }
});

/** Fills an empty room with the pins and the whiteboard of the bakers. */
export const furnishBakers = handler<
  RequiresOwner<{
    pins: OldPin[];
    lines: { text: string; by: string; days: number }[];
  }>,
  State
>(({ pins, lines }, s, { time }) => {
  if (s.bakerPins.length > 0) throw new Error("The room already has pins.");
  for (const one of pins) {
    s.bakerPins.push(oldRow(one, time));
    const pin = s.bakerPins.at(-1);
    if (pin !== undefined) {
      for (const note of one.notes) {
        const at = time - note.days * DAY;
        const { who, did, words } = note;
        s.bakerNotes.push({ pin, who, did, words, at });
      }
    }
  }
  for (const line of lines) {
    s.whiteboard.push({
      text: line.text,
      by: line.by,
      at: time - line.days * DAY,
    });
  }
});
