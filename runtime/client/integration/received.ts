/** Reads the messages that a page's socket receives, from outside the page. */

// deno-lint-ignore no-external-import -- Restores a message without a wait, which keeps the order.
import { inflateRawSync } from "node:zlib";

import {
  type Bytes,
  COMPRESSED,
  FrameReader,
  MAX_FRAME_BYTES,
} from "../src/protocol/mod.ts";

/** Returns a received message, restored if the server compressed it. */
export function receivedMessage(payload: Uint8Array): Bytes {
  const bytes = new Uint8Array(payload);
  if (bytes[5] !== COMPRESSED) return bytes;
  const reader = new FrameReader(bytes.subarray(10), "payload");
  const size = reader.u32();
  if (size > MAX_FRAME_BYTES) throw new RangeError("Oversized message");
  const message = new Uint8Array(
    inflateRawSync(reader.blob(), { maxOutputLength: size }),
  );
  if (message.length !== size) throw new RangeError("Short message");
  return message;
}
