/** Says whether a typed number can be right. */

import { shortDate } from "./dates.ts";
import {
  amount,
  type Entry,
  type Kind,
  type Point,
  readNumber,
} from "./meter.ts";
import { daily, usualPerDay } from "./use.ts";

/**
 * What the page thinks of an entry. Only a good one is saved at once. An odd one
 * is saved if the person says that it is right.
 */
export type Verdict = {
  kind: "empty" | "wrong" | "odd" | "good";
  text: string;

  /** The numbers to store, if the entry is good or odd. */
  value: number;
  oldEnd?: number;
};

function wrong(text: string): Verdict {
  return { kind: "wrong", text, value: 0 };
}

/**
 * Compares an entry with the readings before and after its day, which are in the
 * order of their days. So a reading that somebody adds later has to fit between
 * its neighbors. The page shows the text, and the handler that saves asks the
 * same function.
 */
export function judge(
  entry: Entry,
  points: readonly Point[],
  meter: { kind: Kind; unit: string; whole: number; parts: number },
  lastDay: number,
): Verdict {
  const { day, isNew } = entry;
  const typed = readNumber(entry.text, meter);
  if (typed.kind === "nothing") {
    return {
      kind: "empty",
      text: "Type the number. The drums show it as the meter does.",
      value: 0,
    };
  }
  if (typed.kind === "problem") return wrong(typed.text);
  if (day > lastDay) return wrong("This day is still to come.");
  // That is January 1, 1900. A date field takes "27" as the year 27.
  if (day < -25567) return wrong("Write all four digits of the year.");
  const value = typed.value;
  const before = points.findLast((point) => point.day < day);
  const after = points.find((point) => point.day > day);

  // The old meter has to end somewhere after the reading before.
  const old = readNumber(entry.oldText, meter);
  if (isNew && old.kind === "problem") return wrong(`Old meter: ${old.text}`);
  const oldEnd = isNew && old.kind === "number" ? old.value : undefined;

  if (after !== undefined) {
    if (isNew && after.isNew === true) {
      return wrong(
        `The new meter begins on ${
          shortDate(after.day)
        } already. Remove that reading first.`,
      );
    }
    const most = after.isNew === true ? after.oldEnd : after.value;
    if (most !== undefined && value > most) {
      return wrong(
        `That is more than the ${amount(most, meter.parts)} ${
          after.isNew === true ? "at the end of this meter" : "after it"
        }, on ${shortDate(after.day)}.`,
      );
    }
  }
  if (before === undefined) {
    return isNew
      ? wrong("There is no reading of an old meter before this day.")
      : { kind: "good", text: "This is the first reading.", value };
  }
  const then = shortDate(before.day);
  if (oldEnd !== undefined && oldEnd < before.value) {
    return wrong(
      `The old meter showed ${
        amount(before.value, meter.parts)
      } on ${then}. It cannot end with less.`,
    );
  }
  if (!isNew && value < before.value) {
    return wrong(
      `That is less than the ${
        amount(before.value, meter.parts)
      } on ${then}. Check the digits. Is the meter new?`,
    );
  }
  if (isNew && oldEnd === undefined) {
    return {
      kind: "good",
      text:
        `The use since ${then} stays unknown, because the old meter has no last number.`,
      value,
    };
  }
  const use = (oldEnd ?? value) - before.value + (isNew ? value : 0);
  const rate = use / (day - before.day);
  const text = `${amount(use, meter.parts)} ${meter.unit} since ${then}, or ${
    daily(rate, meter.kind)
  } a day`;
  const usual = usualPerDay(points, before.day);
  if (usual !== undefined && usual > 0) {
    let problem = "";
    if (rate > 5 * usual) {
      problem = `That is ${Math.round(rate / usual)} times as much as usual.`;
    } else if (after !== undefined && after.isNew !== true) {
      // A number that is too low leaves too much for the days after it.
      const rest = (after.value - value) / (after.day - day);
      if (rest > 5 * usual) {
        problem = `That leaves ${daily(rest, meter.kind)} a day until ${
          shortDate(after.day)
        }.`;
      }
    }
    if (problem !== "") {
      return {
        kind: "odd",
        text: `${text}. ${problem} Check the digits.`,
        value,
        oldEnd,
      };
    }
  }
  return { kind: "good", text: `${text}.`, value, oldEnd };
}
