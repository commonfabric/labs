/** What is stored for a friend, and what follows from the day of the last call. */

import { dateOf, inWords } from "./dates.ts";

export interface Friend {
  /** Anybody, also a person who never opens this page. So it is a plain name. */
  name: string;

  /** How many days may pass between two calls. */
  every: number;

  /** The day of the last call, such as "2027-01-02". Absent before the first. */
  day?: string;

  /** What you talked about on that day. */
  note: string;

  /** The day until which this friend is put off. */
  later?: string;

  /** Whether it came with a new page. The first friend of your own removes it. */
  example?: boolean;

  /**
   * How many days ago the call was, for an example. This file cannot hold its
   * day, because nobody knows when the page is opened for the first time.
   */
  ago?: number;
}

/** What a friend's row said before the next call. */
export interface Talk {
  friend: Friend;
  day?: string;
  note: string;
  later?: string;
}

export type StartingFriends = [
  {
    name: "Mara";
    every: 30;
    note:
      "Starts the new job in March. Ask how the last weeks at the old one went.";
    example: true;
    ago: 41;
  },
  {
    name: "Grandpa Emil";
    every: 7;
    note: "The hip is better. Wants to see photos of the garden.";
    example: true;
    ago: 9;
  },
  {
    name: "Tomás";
    every: 91;
    note: "Found a flat in Porto, with a balcony. Moves in the spring.";
    example: true;
    ago: 30;
  },
  {
    name: "Aiko";
    every: 30;
    note: "Reads the book that I sent. No spoilers!";
    example: true;
    ago: 12;
  },
  {
    name: "Aunt Ruth";
    every: 14;
    note: "The choir sings on the first Sunday of the month.";
    example: true;
    ago: 6;
  },
  {
    name: "Jonas";
    every: 91;
    note: "Trains for the half marathon in May.";
    example: true;
    ago: 78;
  },
  {
    name: "Priya";
    every: 30;
    note: "Maya lost her first tooth.";
    example: true;
    ago: 26;
  },
];

/** How a friend stands today. */
export interface Standing {
  kind: "due" | "put off" | "fine";

  /** Days until the next call. Below zero, it is late. */
  left: number;

  /** The part of the time between two calls that is over. From 1 on, it is due. */
  share: number;
}

/** The day of the last call as a text, also for an example. */
export function lastDay(
  friend: Friend,
  today: Temporal.PlainDate,
): string | undefined {
  if (friend.day !== undefined) return friend.day;
  return friend.ago === undefined
    ? undefined
    : today.subtract({ days: friend.ago }).toString();
}

/** Days since a day. One that begins earlier than in UTC counts as today. */
export function daysSince(day: string, today: Temporal.PlainDate): number {
  return Math.max(0, Temporal.PlainDate.from(day).until(today).days);
}

export function standingOf(
  friend: Friend,
  today: Temporal.PlainDate,
): Standing {
  const day = lastDay(friend, today);
  const passed = day === undefined ? friend.every : daysSince(day, today);
  const left = friend.every - passed;
  const share = passed / friend.every;
  const later = friend.later;
  // Days that are written like "2027-01-02" sort correctly as texts.
  if (later !== undefined && later > today.toString()) {
    const wait = today.until(Temporal.PlainDate.from(later)).days;
    return { kind: "put off", left: wait, share };
  }
  return { kind: left <= 0 ? "due" : "fine", left, share };
}

/** Such as "3 days late", "due tomorrow" or "put off until January 9". */
export function standingText(
  friend: Friend,
  standing: Standing,
  today: Temporal.PlainDate,
): string {
  const { kind, left } = standing;
  if (kind === "put off") {
    return `put off until ${inWords(today.add({ days: left }), today)}`;
  }
  if (lastDay(friend, today) === undefined) return "no call yet";
  if (left === 0) return "due today";
  if (left === 1) return "due tomorrow";
  if (left > 1) return `due in ${left} days`;
  return left === -1 ? "1 day late" : `${-left} days late`;
}

/** Such as "Next: Priya, due in 4 days". */
export function nextText(
  friend: Friend,
  standing: Standing,
  today: Temporal.PlainDate,
): string {
  return `Next: ${friend.name}, ${standingText(friend, standing, today)}`;
}

/** The choices for `every`. Another number can come from a made-up event. */
export function rhythmText(every: number): string {
  switch (every) {
    case 7:
      return "every week";
    case 14:
      return "every two weeks";
    case 30:
      return "every month";
    case 61:
      return "every two months";
    case 91:
      return "every three months";
    case 182:
      return "twice a year";
    default:
      return "";
  }
}

/** The names of the friends who are due, in one sentence. */
export function headline(names: string[]): string {
  const [first, second, third] = names;
  if (first === undefined) return "Nobody is due";
  if (second === undefined) return `Time to call ${first}`;
  if (third === undefined) return `Time to call ${first} and ${second}`;
  return names.length === 3
    ? `Time to call ${first}, ${second} and ${third}`
    : `Time to call ${first}, ${second} and ${names.length - 2} more`;
}

/** The day of a call, such as "Last time, on December 20". */
export function lastText(
  day: string | undefined,
  today: Temporal.PlainDate,
): string {
  if (day === undefined) return "You have not written down a call yet.";
  const days = daysSince(day, today);
  if (days === 0) return "You talked today";
  if (days === 1) return "You talked yesterday";
  return `Last time, on ${inWords(dateOf(day), today)}`;
}
