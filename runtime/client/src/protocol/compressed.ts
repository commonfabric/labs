/** Restores a message whose long texts the server has compressed (CONN-27). */

import {
  type Bytes,
  FrameReader,
  MAX_FRAME_BYTES,
  readEnvelope,
} from "./binary.ts";

/** The kind of the envelope that holds a compressed message. */
export const COMPRESSED = 45;

/**
 * Returns the message inside an envelope. Rejects an envelope that states more
 * bytes than a message may have, and one whose stream does not hold exactly as
 * many bytes as it states.
 */
export async function decompress(envelope: Bytes): Promise<Bytes> {
  const { kind, body } = readEnvelope(envelope);
  const reader = new FrameReader(body, "payload");
  const size = reader.u32();
  const stream = reader.blob();
  reader.endMessage();
  if (kind !== COMPRESSED || size > MAX_FRAME_BYTES) {
    throw new RangeError("Invalid compressed message");
  }
  const message = new Uint8Array(size);
  let offset = 0;
  const parts = new Blob([stream]).stream().pipeThrough(
    new DecompressionStream("deflate-raw"),
  ).getReader();
  while (true) {
    const { done, value } = await parts.read();
    if (done) break;
    if (value.length > size - offset) {
      parts.cancel().catch(() => {});
      throw new RangeError("Oversized compressed message");
    }
    message.set(value, offset);
    offset += value.length;
  }
  if (offset !== size) throw new RangeError("Short compressed message");
  if (readEnvelope(message).kind === COMPRESSED) {
    throw new TypeError("Unexpected nested compression");
  }
  return message;
}
