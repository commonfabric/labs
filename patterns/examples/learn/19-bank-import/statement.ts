import { decode } from "@commonfabric/pattern-language";
import { readCsv } from "./csv.ts";
import { plural } from "./format.ts";

export type Category =
  | "Groceries"
  | "Home"
  | "Eating out"
  | "Transport"
  | "Health"
  | "Fun"
  | "Income"
  | "Other";

export function categories(): Category[] {
  return [
    "Groceries",
    "Home",
    "Eating out",
    "Transport",
    "Health",
    "Fun",
    "Income",
    "Other",
  ];
}

/** One payment of a statement. */
export interface Booking {
  /** The day as YYYY-MM-DD. Such texts sort in the order of the days. */
  day: string;
  payee: string;
  /** What the payment cost, in whole cents. Money that came in is negative. */
  spent: number;
}

/** Why a line of the statement could not be read. */
export interface Mistake {
  place: string;
  reason: string;
}

/** What a statement says. */
export interface Reading {
  bookings: Booking[];
  mistakes: Mistake[];
}

/** The texts of one line or item, before they are checked. */
interface Entry {
  place: string;
  date: string;
  payee: string;
  amount: string;
}

/** The result of taking a text apart into entries. */
interface Entries {
  entries: Entry[];
  mistakes: Mistake[];
}

/**
 * Reads "-1,234.50", "1.234,50" and "12" as whole cents. Anything else gives
 * undefined, so that a wrong guess never ends up in a sum. "1.125" is such a
 * text, because it can be one and an eighth or more than a thousand.
 */
export function readCents(text: string): number | undefined {
  // Some banks write the minus of printed text, which is another character.
  const amount = text.replace("\u2212", "-");
  // The last mark separates the cents if at most two digits follow it. Every
  // other mark only groups the digits by three.
  const mark = Math.max(amount.lastIndexOf("."), amount.lastIndexOf(","));
  const hasCents = mark >= 0 && amount.length - mark <= 3;
  const whole = hasCents ? amount.slice(0, mark) : amount;
  const cents = hasCents ? amount.slice(mark + 1) : "";
  const [first = "", ...groups] = whole.split(
    (amount.charAt(mark) === ".") === hasCents ? "," : ".",
  );
  if (groups.length > 0) {
    const size = Math.abs(Number(first));
    const grouped = size >= 1 && size <= 999 &&
      groups.every((group) => group.length === 3);
    if (!grouped || (!hasCents && groups.length === 1)) return undefined;
  }
  const digits = `${first}${groups.join("")}${cents.padEnd(2, "0")}`;
  const total = Number(digits);
  return /^[+-]?\d{3,}$/.test(digits) && Number.isSafeInteger(total)
    ? total
    : undefined;
}

/** Reads 2026-12-24 and 24.12.2026, and gives the first form. */
export function readDay(text: string): string | undefined {
  const iso = text.includes(".")
    ? text.split(".").toReversed().map((part) => part.padStart(2, "0"))
      .join("-")
    : text;
  // `Temporal.PlainDate.from` would stop the whole import at a wrong date, and
  // `decode` does not.
  const day = decode<Temporal.PlainDate>(iso);
  return day.status === "fulfilled" ? day.value.toString() : undefined;
}

function mentions(name: string, words: string[]): boolean {
  return words.some((word) => name.includes(word));
}

/** Guesses what a payment was for from the name of the payee. */
export function guessCategory({ payee, spent }: Booking): Category {
  if (spent < 0) return "Income";
  const name = payee.toLowerCase();
  if (mentions(name, ["market", "grocer", "bakery"])) return "Groceries";
  if (mentions(name, ["rent", "power", "water", "insurance"])) return "Home";
  if (mentions(name, ["cafe", "pizza", "restaurant"])) return "Eating out";
  if (mentions(name, ["rail", "bus", "taxi", "bike"])) return "Transport";
  if (mentions(name, ["pharmacy", "dentist", "doctor"])) return "Health";
  if (mentions(name, ["cinema", "book", "music", "game"])) return "Fun";
  return "Other";
}

function fromCsv(text: string): Entries {
  const [header, ...rows] = readCsv(text);
  const names = (header?.fields ?? []).map((name) => name.toLowerCase());
  const date = names.indexOf("date");
  const payee = names.indexOf("payee");
  const amount = names.indexOf("amount");
  const entries: Entry[] = [];
  const mistakes: Mistake[] = [];
  if (date < 0 || payee < 0 || amount < 0) {
    mistakes.push({
      place: "Line 1",
      reason: "It has to name the columns Date, Payee and Amount.",
    });
    return { entries, mistakes };
  }
  for (const { line, fields, unclosed } of rows) {
    const place = `Line ${line}`;
    if (unclosed) {
      mistakes.push({
        place,
        reason: "A quotation mark opens here and never closes.",
      });
    } else if (fields.length !== names.length) {
      mistakes.push({
        place,
        reason: `It has ${
          plural(fields.length, "field")
        } instead of ${names.length}.`,
      });
    } else {
      entries.push({
        place,
        date: fields[date] ?? "",
        payee: fields[payee] ?? "",
        amount: fields[amount] ?? "",
      });
    }
  }
  return { entries, mistakes };
}

function fromJson(text: string): Entries {
  const entries: Entry[] = [];
  const mistakes: Mistake[] = [];
  // With a complete type here, one wrong item would refuse the whole text. So
  // the items are `unknown`, and `decode` checks each one on its own.
  const items: unknown[] = JSON.parse(text);
  for (const [i, value] of items.entries()) {
    const place = `Item ${i + 1}`;
    const item = decode<{ date: string; payee: string; amount: number }>(value);
    if (item.status === "fulfilled") {
      const { date, payee, amount } = item.value;
      entries.push({ place, date, payee, amount: amount.toFixed(2) });
    } else {
      mistakes.push({ place, reason: item.reason });
    }
  }
  return { entries, mistakes };
}

/**
 * Reads a statement. A line that cannot be read becomes a mistake and does not
 * stop the others.
 */
export function readStatement(text: string): Reading {
  // One press can do a limited amount of work. So refuse a long text with a
  // sentence that helps, before any work on it.
  if (text.length > 12_000) {
    throw new Error("This text is too long. Paste a part of it at a time.");
  }
  const bookings: Booking[] = [];
  // Some files start with an invisible mark (U+FEFF), which `trim` removes too.
  const json = text.trim();
  const { entries, mistakes } = json.startsWith("[")
    ? fromJson(json)
    : fromCsv(text);
  if (entries.length > 80) {
    throw new Error("Paste at most 80 payments at a time.");
  }
  for (const { place, date, payee, amount } of entries) {
    const day = readDay(date);
    const cents = readCents(amount);
    if (day === undefined) {
      mistakes.push({ place, reason: `"${date}" is not a date.` });
    } else if (cents === undefined) {
      mistakes.push({ place, reason: `"${amount}" is not a clear amount.` });
    } else {
      // A statement writes money that leaves the account with a minus.
      bookings.push({ day, payee, spent: 0 - cents });
    }
  }
  return { bookings, mistakes };
}
