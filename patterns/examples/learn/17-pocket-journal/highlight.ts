/** Shows where a search found its words. */

import type { SearchSpan } from "@commonfabric/pattern-language";

/** Puts the words that were found in bold. */
export function highlight(text: string, spans: readonly SearchSpan[]): string {
  const parts: string[] = [];
  let done = 0;
  for (const span of spans) {
    parts.push(text.slice(done, span.start));
    parts.push(`**${text.slice(span.start, span.end)}**`);
    done = span.end;
  }
  parts.push(text.slice(done));
  return parts.join("");
}
