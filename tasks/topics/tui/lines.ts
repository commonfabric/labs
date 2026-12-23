/**
 * Line-offset helpers for turning character offsets into 0-based line indices.
 */

/** Char offset where each line begins. */
export function computeLineStarts(text: string): number[] {
  const starts = [0];
  for (let i = 0; i < text.length; i++) {
    if (text[i] === "\n") starts.push(i + 1);
  }
  return starts;
}

/** Index of the line containing `offset` (binary search over line starts). */
export function lineIndexOf(
  lineStarts: readonly number[],
  offset: number,
): number {
  return Math.max(0, firstIndexAtLeast(lineStarts, offset + 1) - 1);
}

/**
 * Returns the index of the first of the ascending `values` that is at least
 * `bound`, or the length of `values` when none is.
 */
function firstIndexAtLeast(
  values: readonly number[],
  bound: number,
): number {
  let lo = 0;
  let hi = values.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (values[mid] < bound) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}
