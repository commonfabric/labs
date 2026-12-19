/** Projects conversation views, bounded windows and display labels. */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** A message's location in the conversation and its timestamp on the row clock. */
export interface ViewItem {
  key: string;
  sentAt: number;
  replyTo?: {
    thread?: string;
    quotes?: string;
    shownIn: "main" | "thread" | "both";
  };
}

/** Accepts one Unicode recommended emoji sequence, including joined sequences. */
export function isSingleEmoji(text: string): boolean {
  return /^\p{RGI_Emoji}$/v.test(text);
}

/** Thread-only replies stay out of the main conversation. */
export function isInMain(reply: ViewItem["replyTo"]): boolean {
  return reply === undefined || reply.shownIn !== "thread";
}

/** Only messages in the main view outside any thread can root one. */
export function isRoot(reply: ViewItem["replyTo"]): boolean {
  return isInMain(reply) && (reply === undefined || reply.thread === undefined);
}

/** Bounds a requested window to the number of messages available. */
export function windowCount(requested: number, max: number): number {
  return Number.isFinite(requested)
    ? Math.min(Math.max(0, Math.floor(requested)), max)
    : 0;
}

/** Locates the oldest or newest run of messages in a view. */
export function windowSlice(length: number, newest: boolean, count: number) {
  const size = windowCount(count, length);
  const start = newest ? length - size : 0;
  const end = start + size;
  return { start, end, hasOlder: start > 0, hasNewer: end < length };
}

/** Truncates a normalized title to fifty Unicode code points including the ellipsis. */
export function threadExcerpt(text: string): string {
  const plain = text.replace(/\s+/gu, " ").trim();
  // In Unicode mode each dot consumes one code point, including a surrogate pair.
  const room = plain.replace(/^(.{49}).{2,}$/su, "$1");
  if (room === plain) return plain;
  const atBreak = /^.{49} /su.test(plain);
  const whole = atBreak ? room : room.replace(/ [^ ]*$/u, "");
  return whole.trimEnd() + "…";
}

/** Public display strings for an already identified person. */
export interface NamedPerson {
  principal: string;
  name?: string;
}

/** Supplies the last six characters only for repeated nonempty names. */
export function sameNameMarks(people: NamedPerson[]) {
  const counts = new Map<string, number>();
  for (const person of people) {
    const name = (person.name ?? "").trim().toLowerCase();
    if (name !== "") counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  return people.map((person) => ({
    principal: person.principal,
    mark: (counts.get((person.name ?? "").trim().toLowerCase()) ?? 0) > 1
      ? "…" + person.principal.slice(-6)
      : "",
  }));
}

interface Input {
  people: Default<NamedPerson[], []>;
  text: Default<string, "">;
  length: Default<number, 0>;
  newest: Default<boolean, true>;
  count?: number;
}

/** Exposes the reader's display projections without granting write access. */
export const ConversationView = pattern((s: PatternState<Input>) => {
  return {
    validReaction: isSingleEmoji(s.text),
    marks: sameNameMarks(s.people),
    excerpt: threadExcerpt(s.text),
    window: windowSlice(s.length, s.newest, s.count ?? 0),
    size: windowCount(s.count ?? 0, s.length),
  };
});
