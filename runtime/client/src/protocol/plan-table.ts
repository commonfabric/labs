/** The table of plans in a delivery, by the hash of each plan's encoding. */

import { type Bytes, FrameReader, FrameWriter } from "./binary.ts";

/** Reads a table. The bytes are views of it. */
export function readPlanTable(table: Bytes): Map<string, Bytes> {
  if (!table.length) return new Map();
  const read = new FrameReader(table, "payload");
  const entries = read.list(() =>
    [read.bytes(32).toHex(), read.blob()] as const
  );
  read.end();
  const plans = new Map(entries);
  if (plans.size !== entries.length) throw new TypeError("Duplicate plan");
  return plans;
}

/** Writes a table with the plans in the order of the map. */
export function writePlanTable(plans: ReadonlyMap<string, Bytes>): Bytes {
  const writer = new FrameWriter("payload");
  writer.list([...plans], ([hash, bytes]) => {
    writer.bytes(Uint8Array.fromHex(hash));
    writer.blob(bytes);
  });
  return writer.finish();
}
