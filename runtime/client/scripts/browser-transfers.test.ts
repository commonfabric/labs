/** Checks the deliveries seen by browser socket probes. */

import { deflateSync } from "@node/zlib";
import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { encodeMessage } from "../src/protocol/mod.ts";
import { browserFrame } from "./browser-transfers.ts";

describe("browserFrame()", () => {
  it("reads one complete delivery and rejects extra bytes after it", () => {
    const frame = encodeMessage({
      kind: "frame",
      seq: 1n,
      plans: new Uint8Array(),
      identifiers: new Uint8Array(8192),
      labels: new Uint8Array(),
      deltas: [],
      outcomes: [],
    });
    const stream = deflateSync(frame);
    const bytes = new Uint8Array(5 + stream.length + 1);
    new DataView(bytes.buffer).setUint32(1, frame.length, true);
    bytes.set(stream, 5);
    bytes[bytes.length - 1] = 1;

    expect(browserFrame(frame)).toEqual(frame);
    expect(browserFrame(bytes.subarray(0, -1))).toEqual(frame);
    expect(() => browserFrame(bytes)).toThrow(TypeError);
  });
});
