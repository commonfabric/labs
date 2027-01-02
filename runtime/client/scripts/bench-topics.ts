/** Encodes single Topics writes and checks the server's projected UI lists. */

import {
  type Bytes,
  type FrameMessage,
  FrameWriter,
} from "../src/protocol/mod.ts";
import { projectionEdits } from "../src/protocol/rows.ts";

/** Matches the handler's one-element rows argument, including typed references. */
export function topicRows(
  text: string,
  parent?: { relation: number; id: string },
) {
  const w = new FrameWriter("payload");
  w.u32(1);
  w.u32(0);
  w.u8(8);
  w.u32(1);
  w.u8(9);
  w.u32(parent ? 5 : 4);
  const string = (key: number, value: string) => {
    w.u32(key);
    w.u8(4);
    w.text(value);
  };
  string(0, "Guest");
  if (!parent) string(1, "");
  // The continuation array precedes the removal flag in a reply.
  w.u32(parent ? 1 : 2);
  w.u8(8);
  w.u32(0);
  if (parent) {
    w.u32(2);
    w.u8(1);
    w.bool(false);
  }
  string(3, text);
  if (parent) {
    w.u32(4);
    w.u8(10);
    w.u32(parent.relation);
    w.bytes(Uint8Array.fromHex(parent.id));
  }
  return w.finish();
}

/** The mention picker supplies a topic number and a typed target row. */
export function citeTopic(number: number, relation: number, target: string) {
  const w = new FrameWriter("payload");
  w.u32(2);
  w.u32(0);
  w.u8(3);
  w.f64(number);
  w.u32(1);
  w.u8(10);
  w.u32(relation);
  w.bytes(Uint8Array.fromHex(target));
  return w.finish();
}

/** Reads the fields of the row that a root delta changes in a view. */
function projectedRow(
  bytes: Bytes,
  view: number,
  id: string,
  inserted: boolean,
) {
  const edits = projectionEdits(bytes, true, "review")
    .filter((window) => window.view === view && window.template === 1)
    .flatMap((window) => window.edits);
  const of = (kind: "remove" | "place") =>
    edits.filter((edit) => edit.kind === kind && edit.id === id).length;
  if (of("remove")) throw new Error("Expected Topics row was removed");
  if (of("place") > 1) throw new Error("Duplicate Topics placement");
  const updates = edits.flatMap((edit) =>
    // An edit with `support` is of a row that the list does not show itself.
    edit.kind === "update" && edit.support === undefined && edit.id === id
      ? [edit.fields]
      : []
  );
  if (updates.length > 1) throw new Error("Duplicate Topics update");
  if (!updates.length || (inserted && !of("place"))) {
    throw new Error("Missing Topics row in view " + view);
  }
  return updates[0];
}

/** Requires the row and its expected cells in the named UI list. */
export function checkTopic(
  frame: FrameMessage,
  view: number,
  id: string,
  expected: Record<number, string | number>,
  operation: "insert" | "update" = "insert",
) {
  const delta = frame.deltas.find((d) => d.subId === 1);
  if (!delta) throw new Error("Missing Topics subscription delta");
  const fields = projectedRow(delta.delta, view, id, operation === "insert");
  for (const [key, value] of Object.entries(expected)) {
    const cell = fields.get(Number(key))?.value;
    if (
      (cell?.kind !== "number" && cell?.kind !== "text") || cell.value !== value
    ) {
      throw new Error("Unexpected Topics field " + key + " in view " + view);
    }
  }
}
