/** Amounts of money, counted in whole cents. */

/** "450" cents as "$4.50". */
export function dollars(cents: number): string {
  return `$${(cents / 100).toFixed(2)}`;
}

/** The cents in a text such as "4.50", "4,5" or "$4", or 0 for other texts. */
export function centsIn(text: string): number {
  const match = text.trim().match(/^\$?(\d{1,4})(?:[.,](\d{1,2}))?$/);
  if (match === null) return 0;
  const part = (match[2] ?? "").padEnd(2, "0");
  return Number(match[1]) * 100 + Number(part);
}
