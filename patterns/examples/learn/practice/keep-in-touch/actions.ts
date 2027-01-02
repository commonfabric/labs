/** What the page stores, and the handlers that change it. */

import {
  decode,
  type Default,
  handler,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";
import { dayNumber } from "./dates.ts";
import {
  type Friend,
  lastDay,
  rhythmText,
  type StartingFriends,
  type Talk,
} from "./friends.ts";

/** "taken back" is "change" after a press on "The last call did not happen". */
type Panel = "closed" | "change" | "taken back" | "remove" | "removed";

export interface State {
  friends: Default<Friend[], StartingFriends>;

  /** The calls before the last one. The last one is in the row of the friend. */
  talks: Default<Talk[], []>;

  /** The friend whose card this tab shows. Without one, it shows who is due. */
  selected: PerSession<Friend | undefined>;

  /** What is open below the card. */
  panel: PerSession<Default<Panel, "closed">>;

  /**
   * What the date field shows: the day from when the fields were opened. A day
   * that comes back into the field while somebody types would make it begin the
   * year again.
   */
  shownDay: PerSession<Default<string, "">>;

  /** What the friend's row said when this tab began to change the note. */
  noteBefore: PerSession<string | undefined>;
}

export const select = handler<{ friend: Friend }, State>(({ friend }, s) => {
  s.selected = friend;
  s.panel = "closed";
});

/**
 * Starts the time again. What the row said before goes into `talks`, where
 * `takeBack` finds it.
 *
 * `utcDay` is the day in UTC. In the evening in America, it is the next day
 * already.
 */
export const talked = handler<{ friend: Friend }, State>(
  ({ friend }, s, { utcDay }) => {
    const today = dayNumber(utcDay);
    const day = lastDay(friend, today);
    // Another friend could be due now. The card stays, because it asks for a line.
    s.selected = friend;
    s.panel = "closed";
    // The second of two quick presses finds the call of today.
    if (day !== undefined && day >= today.toString()) return;
    s.talks.push({ friend, day, note: friend.note, later: friend.later });
    friend.day = today.toString();
    friend.note = "";
    friend.later = undefined;
  },
);

/**
 * The last call did not happen. The one before it is the last one again. The
 * page sends the day that it showed, so a second press does not take back the
 * call before too.
 */
export const takeBack = handler<
  { friend: Friend; day: string },
  State
>(({ friend, day }, s) => {
  // An example has no day of its own.
  if (friend.day !== undefined && friend.day !== day) return;
  const before = s.talks.findLast((talk) => talk.friend === friend);
  friend.day = before?.day;
  friend.note = before?.note ?? "";
  friend.later = before?.later;
  friend.ago = undefined;
  s.shownDay = before?.day ?? "";
  if (before !== undefined) s.talks.remove(before);
  s.selected = friend;
  // Everything stays in its place, so the second press of a double click does
  // not meet another button.
  if (s.panel === "change") s.panel = "taken back";
});

/** Adds a line to what you wrote about the last call. */
export const addLine = handler<{ friend: Friend; line: string }, State>(
  ({ friend, line }) => {
    if (line.trim() === "") return;
    const note = friend.note === ""
      ? line.trim()
      : `${friend.note}\n${line.trim()}`;
    if (note.length > 1000) throw new Error("Use up to 1,000 letters.");
    friend.note = note;
  },
);

/** Counts from today, so a second press changes nothing. */
export const putOff = handler<{ friend: Friend; days: number }, State>(
  ({ friend, days }, s, { utcDay }) => {
    if (days < 1 || days > 365) {
      throw new Error("Put somebody off for 1 to 365 days.");
    }
    friend.later = dayNumber(utcDay + days).toString();
    s.selected = friend;
  },
);

export const stopWaiting = handler<{ friend: Friend }, State>(
  ({ friend }, s) => {
    friend.later = undefined;
    s.selected = friend;
  },
);

/** `friend` is the one on the card, which can be there without a press. */
export const open = handler<{ friend: Friend; panel: Panel }, State>(
  ({ friend, panel }, s, { utcDay }) => {
    s.selected = friend;
    s.panel = panel;
    s.shownDay = lastDay(friend, dayNumber(utcDay)) ?? "";
  },
);

/** The name for a new friend, or for one who has another name now. */
function checkName(text: string, others: string[]): string {
  const name = text.trim();
  if (name === "") throw new Error("Write a name.");
  if (name.length > 40) throw new Error("Use up to 40 letters for the name.");
  if (others.includes(name)) throw new Error("This name is there already.");
  return name;
}

/** The first friend of your own takes the place of the examples. */
function clearExamples(s: PatternState<State>) {
  for (const talk of s.talks.filter((t) => t.friend.example === true)) {
    s.talks.remove(talk);
  }
  for (const friend of s.friends.filter((f) => f.example === true)) {
    s.friends.remove(friend);
  }
}

export const add = handler<{ name: string }, State>((e, s) => {
  const own = s.friends.filter((friend) => friend.example !== true);
  const name = checkName(e.name, own.map((friend) => friend.name));
  if (own.length >= 24) throw new Error("The circle has room for 24 friends.");
  clearExamples(s);
  s.friends.push({ name, every: 30, note: "" });
  s.selected = s.friends.at(-1);
  s.panel = "change";
  s.shownDay = "";
});

/** An example that gets another name is a friend of yours from then on. */
export const rename = handler<{ friend: Friend; name: string }, State>(
  (e, s, { utcDay }) => {
    const { friend } = e;
    const others = s.friends.filter((other) => other !== friend);
    friend.name = checkName(e.name, others.map((other) => other.name));
    friend.day = lastDay(friend, dayNumber(utcDay));
    friend.example = undefined;
  },
);

export const setEvery = handler<{ friend: Friend; value: string }, State>(
  ({ friend, value }) => {
    const every = Number(value);
    if (rhythmText(every) === "") throw new Error("Choose how often.");
    friend.every = every;
  },
);

/** While a person types the year 2027, the field sends the years 2, 20 and 202. */
export const setDay = handler<{ friend: Friend; value: string }, State>(
  ({ friend, value }, _, { utcDay }) => {
    // It sends "" while the day does not exist yet.
    if (value === "") return;
    const day = decode<Temporal.PlainDate>(value);
    if (day.status !== "fulfilled") throw new Error("Enter a date.");
    if (day.value.year < 1000) return;
    // In Sydney, the next day has begun for half of the day in UTC.
    if (Temporal.PlainDate.compare(day.value, dayNumber(utcDay + 1)) > 0) {
      throw new Error("This day is still to come.");
    }
    const newDay = day.value.toString();
    // A later day is another call. So nobody has to wait for one any more.
    if (newDay > (lastDay(friend, dayNumber(utcDay)) ?? "")) {
      friend.later = undefined;
    }
    friend.day = newDay;
  },
);

export const beginNote = handler<{ friend: Friend }, State>(
  ({ friend }, s) => {
    s.noteBefore = friend.note;
  },
);

/**
 * The field sends the whole note. If somebody else has added a line since this
 * person began to write, both texts stay.
 */
export const setNote = handler<{ friend: Friend; value: string }, State>(
  ({ friend, value }, s) => {
    const alone = (s.noteBefore ?? friend.note) === friend.note;
    const note = alone ? value.trim() : `${friend.note}\n${value}`.trim();
    if (note.length > 1000) throw new Error("Use up to 1,000 letters.");
    friend.note = note;
    s.noteBefore = note;
  },
);

export const remove = handler<{ friend: Friend }, State>(({ friend }, s) => {
  for (const talk of s.talks.filter((talk) => talk.friend === friend)) {
    s.talks.remove(talk);
  }
  s.selected = undefined;
  s.panel = "removed";
  s.friends.remove(friend);
});
