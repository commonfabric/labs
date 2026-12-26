/** Drawing three different places out of a row of people. */

/** Three different positions below `count`, each choice equally likely. */
export interface Three {
  first: number;
  second: number;
  third: number;
}

/**
 * Turns three draws in `[0, 1)` into three different positions. The second
 * draw counts among the positions that the first left, and the third among
 * those that both left.
 */
export function drawThree(
  one: number,
  two: number,
  three: number,
  count: number,
): Three {
  const first = Math.floor(one * count);
  const among = Math.floor(two * (count - 1));
  const second = among >= first ? among + 1 : among;
  const low = Math.min(first, second);
  const high = Math.max(first, second);
  const left = Math.floor(three * (count - 2));
  const above = left >= low ? left + 1 : left;
  return { first, second, third: above >= high ? above + 1 : above };
}
