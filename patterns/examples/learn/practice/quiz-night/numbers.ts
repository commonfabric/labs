/** Reading, writing and comparing numbers. */

/**
 * The number that somebody typed, to three decimals. Commas have to stand
 * between thousands. In many countries "1,5" is one and a half, and not 15.
 */
export function numberIn(text: string): number | undefined {
  const typed = text.trim();
  const grouped = /^[+-]?\d{1,3}(,\d{3})+(\.\d*)?$/;
  if (typed.includes(",") && !grouped.test(typed)) return undefined;
  const plain = typed.replaceAll(",", "");
  const number = Number(plain);
  if (plain === "" || !Number.isFinite(number)) return undefined;
  if (Math.abs(number) > 1e12) return undefined;
  return Math.round(number * 1000) / 1000;
}

/** 40075 as "40,075". */
export function written(number: number): string {
  const [whole, rest] = Math.abs(number).toString().split(".");
  const groups: string[] = [];
  let left = whole ?? "";
  while (left.length > 3) {
    groups.unshift(left.slice(-3));
    left = left.slice(0, -3);
  }
  groups.unshift(left);
  const sign = number < 0 ? "-" : "";
  return sign + groups.join(",") + (rest === undefined ? "" : `.${rest}`);
}
