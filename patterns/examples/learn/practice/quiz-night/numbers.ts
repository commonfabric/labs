/** Reading, writing and comparing numbers. */

/** The number that somebody typed, with or without commas, to three decimals. */
export function numberIn(text: string): number | undefined {
  const plain = text.replaceAll(",", "").trim();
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
