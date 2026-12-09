/**
 * Returns the count of Unicode code points in `text`: a surrogate pair is one,
 * and so is a lone surrogate, which the formats treat as a code point of its
 * own value. Section 12 of `3-json-encoding.md` measures a string's length
 * this way.
 */
export function codePointCountOf(text: string): number {
  let count = 0;
  for (const _ of text) {
    count++;
  }
  return count;
}
