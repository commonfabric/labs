/** Matches the query against a piece name or its summary. */

import {
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";

/** The fields that make a piece searchable. */
export interface Piece {
  /** Name displayed on the link. */
  name: string;

  /** Description beside the link. */
  summary: string;
}

/** Each open browser keeps its own query. */
export type Search = { query: PerSession<Default<string, "">> };

/** Keeps the original spelling and spacing in the field. */
export const search = handler<{ type?: string; value?: string }, Search>(
  (event, s) => {
    if (event.value !== undefined) s.query = event.value;
  },
);

/** A blank query matches every entry. */
export function matches(name: string, summary: string, query: string): boolean {
  const q = query.trim().toLowerCase();
  return name.toLowerCase().includes(q) || summary.toLowerCase().includes(q);
}
