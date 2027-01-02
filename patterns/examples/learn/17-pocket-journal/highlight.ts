/** Shows where a search found its words. */

import type { SearchSpan } from "@commonfabric/pattern-language";

/**
 * Puts the words that were found in bold. The text is Markdown, so a word in an
 * address, a tag, code or the name of a picture stays as it is. Stars would change
 * where a link leads, or would show as stars.
 */
export function highlight(text: string, spans: readonly SearchSpan[]): string {
  const fixed = [
    ...text.matchAll(
      /`[^`]*`|~~~.*?~~~|!\[[^\]]*\]|\]\([^)]*\)|<[^>]*>|https?:\/\/[^\s)]+/gs,
    ),
  ].map((found) => ({
    start: found.index,
    end: found.index + found[0].length,
  }));
  const marks = spans.filter((span) =>
    !fixed.some((one) => one.start < span.end && span.start < one.end)
  );
  const parts: string[] = [];
  let done = 0;
  for (const [i, { start, end }] of marks.entries()) {
    parts.push(text.slice(done, start));
    // In Chinese and Japanese each character is a word, so two words can touch.
    // They share one pair of stars.
    if (marks[i - 1]?.end !== start) parts.push("**");
    parts.push(text.slice(start, end));
    if (marks[i + 1]?.start !== end) parts.push("**");
    done = end;
  }
  parts.push(text.slice(done));
  return parts.join("");
}
