/** Money in whole cents: reading a typed price, adding up a year, showing it. */

export type Every = "week" | "month" | "year";

/**
 * What a typed price means. This is a tagged union: `kind` says which of the
 * three it is, and only an amount has `cents`.
 */
export type Reading =
  | { kind: "nothing" }
  | { kind: "amount"; cents: number }
  | { kind: "problem"; message: string };

/**
 * Reads "12", "12.5", "€12,99" or "12 €". The two parts stay whole numbers,
 * because 19.99 * 100 is 1998.9999999999998.
 */
export function readPrice(text: string): Reading {
  const typed = text.trim().replace(/^€|€$/, "").trim();
  if (typed === "") return { kind: "nothing" };
  const parts = typed.match(/^(\d+)(?:[.,](\d\d?))?$/);
  if (parts === null) {
    return { kind: "problem", message: "Write an amount such as 12.99." };
  }
  // Parentheses in the pattern make a group. `parts[1]` is the text that the
  // first group matched, and a group that starts with `?:` is not counted.
  const euros = Number(parts[1]);
  if (euros > 9999) {
    return { kind: "problem", message: "That is more than 9,999 euros." };
  }
  // "12.5" is 12 euros and 50 cents.
  const cents = Number((parts[2] ?? "").padEnd(2, "0"));
  return { kind: "amount", cents: euros * 100 + cents };
}

/** What the form says below the price. */
export function explain(reading: Reading, every: Every): string {
  switch (reading.kind) {
    case "nothing":
      return "The cost of a year appears here.";
    case "amount":
      // `cents` exists in this case only.
      return `${money(perYear(reading.cents, every))} a year`;
    case "problem":
      return reading.message;
  }
}

/** A year counts as 52 weeks. */
export function perYear(cents: number, every: Every): number {
  switch (every) {
    case "week":
      return cents * 52;
    case "month":
      return cents * 12;
    case "year":
      return cents;
  }
}

/** The cents become a text with a point only here, where they are shown. */
export function money(cents: number): string {
  let euros = `${Math.floor(cents / 100)}`;
  // A comma goes before every three digits, counted from the end.
  for (let at = euros.length - 3; at > 0; at -= 3) {
    euros = `${euros.slice(0, at)},${euros.slice(at)}`;
  }
  return `€${euros}.${`${cents % 100}`.padStart(2, "0")}`;
}
