import { debugStr } from "@commonfabric/data-model";

/** The last code point there is, which no code point follows. */
const LAST_CODE_POINT = "\u{10FFFF}";

/**
 * The strings that begin with `prefix`, as the range `lo <= s < hi` in the
 * order SQLite compares text of its default `BINARY` collation in a UTF-8
 * database: by UTF-8 bytes, which is the order of the strings' code points.
 * `lo` is the prefix. `hi` is the prefix with its last code point advanced to
 * the next one a string can hold, after each trailing U+10FFFF, which has no
 * next one, is dropped; U+D7FF advances to U+E000, past the surrogates. A
 * statement that selects a prefix of an indexed column by that range reads it
 * off the index. `LIKE 'prefix%'` reads no index over a column of `BINARY`
 * collation, because `LIKE` compares case-insensitively, so SQLite visits
 * every row the rest of the statement leaves it.
 *
 * The range does not hold under JavaScript's `<`, which compares UTF-16 code
 * units and so orders U+E000 through U+FFFF after every code point past
 * U+FFFF.
 *
 * @throws When `prefix` holds a lone surrogate, which SQLite stores as U+FFFD
 * and so compares as another string, or when it is empty or holds nothing but
 * U+10FFFF, since then no string bounds the range from above.
 */
export const prefixRange = (prefix: string): { lo: string; hi: string } => {
  if (!prefix.isWellFormed()) {
    throw new TypeError(
      debugStr`No range for the prefix $quote${prefix}, which holds a lone surrogate`,
    );
  }
  // One string per code point, so that a character past U+FFFF is advanced
  // whole rather than by its low surrogate.
  const points = Array.from(prefix);
  while (points.at(-1) === LAST_CODE_POINT) points.pop();
  const last = points.pop()?.codePointAt(0);
  if (last === undefined) {
    throw new TypeError(
      debugStr`No range for the prefix $quote${prefix}, which no string follows`,
    );
  }
  return {
    lo: prefix,
    hi: points.join("") +
      String.fromCodePoint(last === 0xd7ff ? 0xe000 : last + 1),
  };
};
