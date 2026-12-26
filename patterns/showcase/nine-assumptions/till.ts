/** Reads what the till exports: one day per line, `date;receipts;amount`. */

import { countOf } from "./calendar.ts";

export type Take = { day: number; amount: number };

/** Returns the day and the amount of a line, or day 0 for any other line. */
export function takeOf(line: string): Take {
  const parts = line.split(";");
  const amount = Number((parts.at(2) ?? "").trim().replace(",", "."));
  const day = countOf(parts.at(0) ?? "");
  return day > 0 && amount > 0 ? { day, amount } : { day: 0, amount: 0 };
}
