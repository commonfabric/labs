/** Keeps a whole discussion in one readable Topics instance. */

import { decodedLinkOf, getAtPath } from "@commonfabric/state-inspector";

import type { SourceRow } from "./source.ts";

/**
 * The evaluator materializes the output before the directory applies a CRAB
 * cursor. Each unwindowed relation can therefore contribute at most 4096 rows.
 * Count the two relations separately and never split a parent from a reply.
 */
export function boards(rows: SourceRow[], limit?: number) {
  const volumes: SourceRow[][] = [[]];
  const threads = new Map<string, SourceRow[]>();
  for (const row of rows) {
    if (row.reason || row.kind !== "comments") continue;
    const field = getAtPath(row.document?.value, ["topic"]);
    const id = row.parent ??
      (typeof field === "string" ? field : decodedLinkOf(field)?.id);
    if (!id) continue;
    const replies = threads.get(id) ?? [];
    replies.push(row);
    threads.set(id, replies);
  }
  const assigned = new Map<SourceRow, number>();
  let selected = 0;
  let topics = 0;
  let comments = 0;
  for (const row of rows) {
    if (row.reason || row.kind !== "topics") continue;
    if (limit !== undefined && selected++ >= limit) {
      row.reason = "limit";
      continue;
    }
    const replies = threads.get(row.id) ?? [];
    if (topics && (topics >= 4096 || comments + replies.length > 4096)) {
      volumes.push([]);
      topics = comments = 0;
    }
    assigned.set(row, volumes.length - 1);
    topics++;
    for (const reply of replies) {
      if (++comments > 4096) reply.reason = "view-capacity";
      else assigned.set(reply, volumes.length - 1);
    }
  }
  for (const row of rows) volumes[assigned.get(row) ?? 0].push(row);
  return volumes;
}
