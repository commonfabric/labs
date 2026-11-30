import { debugStr } from "@commonfabric/data-model";

/**
 * The strings that begin with `prefix`, as the range `lo <= s < hi`: `lo` is
 * the prefix, and `hi` the prefix with its last character advanced by one. A
 * statement that selects a prefix of an indexed column by that range reads it
 * off the index. `LIKE 'prefix%'` reads no index over a column of SQLite's
 * default `BINARY` collation, because `LIKE` compares case-insensitively, so
 * SQLite visits every row the rest of the statement leaves it.
 *
 * @throws When `prefix` is empty, or ends in a character whose successor is a
 * surrogate half or lies past U+FFFF: past those, the order SQLite compares
 * stored text in, by its UTF-8 bytes, departs from the range written here.
 */
export const prefixRange = (prefix: string): { lo: string; hi: string } => {
  const last = prefix.charCodeAt(prefix.length - 1);
  if (!(last < 0xd7ff || (last >= 0xe000 && last < 0xffff))) {
    throw new TypeError(debugStr`No range for the prefix $quote${prefix}`);
  }
  return {
    lo: prefix,
    hi: prefix.slice(0, -1) + String.fromCharCode(last + 1),
  };
};
