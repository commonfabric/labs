/** Reads what the till exports: one day per line, `date;receipts;amount`. */

import { countOf } from "./calendar.ts";

export type Take = { day: number; amount: number };

/**
 * Returns the day and the amount of a line, or day 0 for any other line. The
 * amount is 0 on a day when the shop was closed.
 */
export function takeOf(line: string): Take {
  const parts = line.split(";");
  const written = (parts.at(2) ?? "").trim().replace(",", ".");
  const amount = written === "" ? -1 : Number(written);
  const day = countOf(parts.at(0) ?? "");
  return day > 0 && amount >= 0 && Number.isFinite(amount)
    ? { day, amount }
    : { day: 0, amount: 0 };
}
