import { codePointCountOf } from "./codePointCountOf.ts";

/**
 * Indicates whether `text` has at most `limit` code points, counted as
 * {@link codePointCountOf} counts them. A string has at least half as many
 * code points as UTF-16 code units, and at most as many, so its length alone
 * settles most strings, and only one between `limit` and twice `limit` code
 * units long is counted. That keeps the check cheap where a format holds every
 * key it reads to a limit, and keeps a very long string from untrusted text
 * from being walked in full.
 */
export function isWithinCodePointLimit(text: string, limit: number): boolean {
  if (text.length <= limit) {
    return true;
  } else if (text.length > 2 * limit) {
    return false;
  }
  return codePointCountOf(text) <= limit;
}
