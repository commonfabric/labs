/** Comparing two versions of a sentence. */

/** Where a sentence differs from an earlier one. */
export interface Change {
  /** What both start with. */
  head: string;
  /** What only the earlier one says. */
  gone: string;
  /** What only the later one says. */
  come: string;
  /** What both end with. */
  tail: string;
}

/** Words without the spaces that nobody sees. */
export function tidy(text: string): string {
  return text.trim().replace(/\s+/g, " ");
}

/** How many words two lists have in common at their start. */
function shared(a: readonly string[], b: readonly string[]): number {
  let count = 0;
  let at = 0;
  for (const word of a) {
    if (count === at && at < b.length && b.at(at) === word) count = count + 1;
    at = at + 1;
  }
  return count;
}

/** The one place where two sentences differ, in whole words. */
export function change(before: string, after: string): Change {
  const a = before.split(" ");
  const b = after.split(" ");
  const head = shared(a, b);
  const tail = shared(a.slice(head).toReversed(), b.slice(head).toReversed());
  return {
    head: b.slice(0, head).join(" "),
    gone: a.slice(head, a.length - tail).join(" "),
    come: b.slice(head, b.length - tail).join(" "),
    tail: b.slice(b.length - tail).join(" "),
  };
}
