import { deepEqual } from "@commonfabric/js-values/deep-equal";

import type { GuestPatch, GuestWindow } from "./contract.ts";

/** Returns sequential edits between two bounded windows (CLIENT-100). */
export function guestWindowPatch(before: GuestWindow, after: GuestWindow) {
  const edits: GuestPatch[] = [];
  const keep = new Set(after.rows.map((row) => row.id));
  // Repeated rows have no unique edit target. Rebuild the window in order.
  if (
    keep.size !== after.rows.length ||
    new Set(before.rows.map((r) => r.id)).size !== before.rows.length
  ) {
    if (!deepEqual(before.rows, after.rows)) {
      for (const { id } of before.rows) edits.push({ kind: "remove", id });
      for (const [index, row] of after.rows.entries()) {
        edits.push({ kind: "add", index, row });
      }
    }
    return { edits, more: after.more };
  }
  const rows = before.rows.filter(({ id }) => {
    if (keep.has(id)) return true;
    edits.push({ kind: "remove", id });
    return false;
  });
  for (const [index, row] of after.rows.entries()) {
    const id = row.id;
    const from = rows[index]?.id === id
      ? index
      : rows.findIndex((item) => item.id === id);
    if (from < 0) {
      edits.push({ kind: "add", index, row });
      rows.splice(index, 0, row);
      continue;
    }
    if (from !== index) {
      edits.push({ kind: "move", id, index });
      rows.splice(index, 0, rows.splice(from, 1)[0]);
    }
    const previous = rows[index].fields;
    const fields: Record<string, unknown> = {};
    for (
      const name of new Set([
        ...Object.keys(previous),
        ...Object.keys(row.fields),
      ])
    ) {
      const value = row.fields[name];
      if (!deepEqual(previous[name], value)) fields[name] = value;
    }
    if (Object.keys(fields).length) edits.push({ kind: "change", id, fields });
  }
  return { edits, more: after.more };
}
