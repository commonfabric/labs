/** Turns pins into the sentences and shapes that people see. */

import type { Principal } from "@commonfabric/pattern-language";

import { pinHead, pinSign, stripDot } from "./look.ts";
import type { Note, Pin } from "./schemas.ts";
import { alongStrip, stationName } from "./stations.ts";

/** Seconds in a day. The time of an event is in seconds. */
const DAY = 86_400;

/** A pin that nobody checked for this many days may no longer be true. */
export const STALE_DAYS = 21;

const MONTHS = "JanFebMarAprMayJunJulAugSepOctNovDec";

/** Returns how many days before `today` a moment was. */
export function daysAgo(today: number, at: number): number {
  return Math.max(0, today - Math.floor(at / DAY));
}

/** Returns a day as people say it: "today", "3 days ago", "on Oct 9". */
export function sayDay(today: number, at: number): string {
  const days = daysAgo(today, at);
  if (days === 0) return "today";
  if (days === 1) return "yesterday";
  if (days < 14) return `${days} days ago`;
  const date = new Date(at * 1000).toISOString();
  const month = 3 * (Number(date.slice(5, 7)) - 1);
  const name = MONTHS.slice(month, month + 3);
  return `on ${name} ${Number(date.slice(8, 10))}`;
}

/** Returns what is known about a pin: "fixed", "unsure" or "true". */
export function condition(pin: Pin, today: number): string {
  if (pin.fixedAt > 0) return "fixed";
  if (pin.doubt !== "") return "unsure";
  if (daysAgo(today, pin.confirmedAt) > STALE_DAYS) return "unsure";
  return "true";
}

/** Returns whether a pin changed since someone's last shift ended. */
export function isNewTo(pin: Pin, leftAt: number, who: Principal): boolean {
  return pin.changedAt > leftAt && pin.changedBy !== who;
}

/** Returns the first words of a pin, short enough for its paper label. */
export function shorten(text: string): string {
  const stop = text.indexOf(". ");
  const second = stop < 0 ? -1 : text.indexOf(". ", stop + 2);
  const end = stop >= 12 ? stop + 1 : second > 0 ? second + 1 : text.length;
  const first = text.slice(0, end);
  return first.length > 46 ? `${first.slice(0, 44).trim()}…` : first;
}

/** Returns why someone can or cannot trust a pin. */
export function trust(pin: Pin, today: number): string {
  if (pin.fixedAt > 0) {
    const days = Math.max(1, Math.round((pin.fixedAt - pin.at) / DAY));
    return `Fixed ${sayDay(today, pin.fixedAt)}, after ${
      days === 1 ? "one day" : `${days} days`
    }.`;
  }
  if (pin.confirmations === 0) {
    return `${pin.by} wrote it ${
      sayDay(today, pin.at)
    }. Nobody has checked it yet.`;
  }
  return `Found true ${
    pin.confirmations === 1 ? "once" : `${pin.confirmations} times`
  } since ${pin.by} wrote it ${
    sayDay(today, pin.at)
  }. Last time by ${pin.confirmedBy}, ${sayDay(today, pin.confirmedAt)}.`;
}

/** Returns what changed about a pin, for someone who was not there. */
export function tellNews(pin: Pin): string {
  if (pin.fixedAt > 0) return `Fixed. ${pin.text}`;
  return pin.doubt === "" ? pin.text : `Not sure any more. ${pin.text}`;
}

/** Returns why a pin may no longer be true, or nothing. */
export function warning(pin: Pin, today: number): string {
  if (pin.fixedAt > 0) return "";
  if (pin.doubt !== "") return `${pin.doubtedBy} is not sure: “${pin.doubt}”`;
  if (daysAgo(today, pin.confirmedAt) > STALE_DAYS) {
    return `Nobody has checked this since ${
      sayDay(today, pin.confirmedAt).replace("on ", "")
    }. Is it still true?`;
  }
  return "";
}

/** Returns the whole meaning of a pin for a screen reader. */
export function describePin(
  pin: Pin,
  today: number,
  leftAt: number,
  who: Principal,
): string {
  const state = condition(pin, today);
  const news = isNewTo(pin, leftAt, who) ? "New. " : "";
  const trusted = state === "fixed"
    ? "Fixed. "
    : state === "unsure"
    ? "May no longer be true. "
    : "";
  return `${stationName(pin.x)}. ${news}${trusted}${pin.text}`;
}

/** Returns what someone did about a pin, with their words in quotes. */
export function tellNote(note: Note): string {
  const words = note.words === "" ? "" : `: “${note.words}”`;
  return `${note.who} ${note.did}${words}`;
}

/** Returns the day of a line, and says so when it belongs to the example. */
export function dateLine(
  today: number,
  at: number,
  author: Principal | undefined,
): string {
  const day = sayDay(today, at);
  return author === undefined ? `${day} · example` : day;
}

/** Returns where a pin hangs, and says so when it belongs to the example. */
export function whereIs(pin: Pin): string {
  const place = stationName(pin.x);
  return pin.author === undefined ? `${place} · example pin` : place;
}

/** Returns the style of a pin's head. */
export function headOf(
  pin: Pin,
  today: number,
  leftAt: number,
  who: Principal,
): string {
  return pinHead(condition(pin, today), isNewTo(pin, leftAt, who));
}

/** Returns the sign in a pin's head. */
export function signOf(pin: Pin, today: number): string {
  return pinSign(condition(pin, today));
}

/** Returns the style of a pin's dot on the strip of places. */
export function dotOf(
  pin: Pin,
  today: number,
  leftAt: number,
  who: Principal,
): string {
  return stripDot(
    alongStrip(pin.x),
    condition(pin, today),
    isNewTo(pin, leftAt, who),
  );
}

/** Returns the name of a signed-in author, or nothing for the example. */
export function signedBy(name: string, author: Principal | undefined): string {
  return author === undefined ? "" : name;
}
