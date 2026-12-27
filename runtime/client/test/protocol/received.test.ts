/** Verifies what the browser tests and benchmarks read from a page's socket. */

// deno-lint-ignore no-external-import -- Compresses as the native server does.
import { deflateRawSync } from "node:zlib";

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { receivedMessage } from "../../integration/received.ts";
import {
  type Bytes,
  COMPRESSED,
  encodeControl,
  FrameWriter,
} from "../../src/protocol/mod.ts";

/** Wraps a message as the server does, stating `size` bytes. */
function compress(message: Bytes, size = message.length): Bytes {
  const writer = new FrameWriter();
  writer.messageKind(COMPRESSED);
  writer.u32(size);
  writer.blob(new Uint8Array(deflateRawSync(message)));
  return writer.finishMessage([]);
}

describe("receivedMessage()", () => {
  const message = encodeControl({
    kind: "closing",
    reason: "restart",
    session: 7,
  });

  it("returns an uncompressed message as it is", () => {
    expect(receivedMessage(message)).toEqual(message);
  });

  it("restores a compressed message", () => {
    expect(receivedMessage(compress(message))).toEqual(message);
  });

  it("throws on a stream that is shorter or longer than stated", () => {
    expect(() => receivedMessage(compress(message, message.length + 1)))
      .toThrow("Short message");
    expect(() => receivedMessage(compress(message, 4))).toThrow();
  });

  it("throws on a stated size above the limit of a message", () => {
    expect(() => receivedMessage(compress(message, 1e9)))
      .toThrow("Oversized message");
  });

  it("leaves the received bytes as they were, so that a count of them is the size received", () => {
    const payload = compress(message);
    const before = payload.slice();
    receivedMessage(payload);
    expect(payload).toEqual(before);
  });
});
