/** Encodes single Topics writes and checks the server's projected UI lists. */

import {
  type Bytes,
  type FrameMessage,
  FrameReader,
  FrameWriter,
  type ResultValue,
} from "../src/protocol/mod.ts";
import { readValue } from "../src/protocol/outcome.ts";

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

/**
 * Reads the leading multi-view projection in a root delta. Its label table
 * spans lists, so every edit consumes labels even for an unrelated list.
 */
function projectedRow(
  bytes: Bytes,
  view: number,
  id: string,
  inserted: boolean,
) {
  const r = new FrameReader(bytes, "payload");
  if (!bytes.length || !r.u32() || r.u8() !== 3) {
    throw new Error("Missing Topics projection");
  }
  let labels = 0;
  const label = () => {
    const index = r.u32();
    if (index > labels) throw new Error("Invalid projection label");
    if (index === labels) {
      labels++;
      r.blob();
    }
  };
  let placed = false, updated = false;
  const fields = new Map<number, ResultValue | undefined>();
  r.list(() => {
    const list = r.u32();
    const slot = r.u32();
    r.list(() => {
      const tag = r.u8();
      if (tag === 3) return label();
      const row = r.bytes(32).toHex();
      const match = list === view && slot === 1 && row === id;
      if (tag === 0) {
        if (match) throw new Error("Expected Topics row was removed");
        return;
      }
      if (tag === 1) {
        r.u32();
        if (match && placed) throw new Error("Duplicate Topics placement");
        if (match) placed = true;
        return;
      }
      if (tag === 4) r.u32();
      else if (tag !== 2) throw new Error("Invalid projection edit");
      const capture = tag === 2 && match;
      if (capture && updated) throw new Error("Duplicate Topics update");
      if (capture) updated = true;
      if (r.bool()) label();
      r.list(() => {
        const key = r.u32();
        let value;
        if (r.bool()) {
          r.bool();
          if (r.bool()) value = readValue(r);
          r.list(label);
          r.list(() => r.bytes(36));
        }
        if (capture) {
          if (fields.has(key)) throw new Error("Duplicate Topics field");
          fields.set(key, value);
        }
      });
    });
  });
  if (!updated || (inserted && !placed)) {
    throw new Error("Missing Topics row in view " + view);
  }
  return fields;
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
    const cell = fields.get(Number(key));
    if (
      (cell?.kind !== "number" && cell?.kind !== "text") || cell.value !== value
    ) {
      throw new Error("Unexpected Topics field " + key + " in view " + view);
    }
  }
}
